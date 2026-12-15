use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, c_void};
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;
use windows::Win32::Foundation::{HANDLE, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_PRIMITIVE_TOPOLOGY,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
use windows::core::{BOOL, GUID, Interface, PCSTR, PCWSTR};

use super::{content, msaa, translate};
use crate::d3d11::{Capture, planar_layout};
use crate::file::Error;
use crate::windows::{
    Comparison, Profile, ProfilePhase, ReplayOptions, ReplayOutcome, ReplayVariant,
    ReplayVariantKind, ValidationReport,
};

fn windows_error(message: impl Into<String>) -> Error {
    Error::Windows(message.into())
}

const SHARED_RESOURCE_FLAGS: u32 = 0x2 | 0x100 | 0x800 | 0x100000 | 0x200000;

pub(super) type EventEditMap<'a> = BTreeMap<u32, Vec<(ObjectId, &'a [u8])>>;

fn replay_resource_desc(desc: &md::ResourceDesc) -> md::ResourceDesc {
    let mut desc = desc.clone();
    match &mut desc.kind {
        md::ResourceKind::Buffer(buffer) => buffer.misc_flags &= !SHARED_RESOURCE_FLAGS,
        md::ResourceKind::Texture1D(texture) => texture.misc_flags &= !SHARED_RESOURCE_FLAGS,
        md::ResourceKind::Texture2D(texture) => texture.misc_flags &= !SHARED_RESOURCE_FLAGS,
        md::ResourceKind::Texture3D(texture) => texture.misc_flags &= !SHARED_RESOURCE_FLAGS,
    }
    desc
}

unsafe fn release_interface(pointer: *mut c_void) {
    let vtable = unsafe { *(pointer as *const *const usize) };
    let release: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(*vtable.add(2)) };
    unsafe { release(pointer) };
}

fn tile_coordinate_to_windows(value: &md::TileCoordinate) -> D3D11_TILED_RESOURCE_COORDINATE {
    D3D11_TILED_RESOURCE_COORDINATE {
        X: value.x,
        Y: value.y,
        Z: value.z,
        Subresource: value.subresource,
    }
}

fn tile_region_to_windows(value: &md::TileRegionSize) -> D3D11_TILE_REGION_SIZE {
    D3D11_TILE_REGION_SIZE {
        NumTiles: value.num_tiles,
        bUseBox: BOOL::from(value.use_box),
        Width: value.width,
        Height: value.height,
        Depth: value.depth,
    }
}

fn wide_string(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

enum ResourceHandle {
    Buffer(ID3D11Buffer),
    Texture1D(ID3D11Texture1D),
    Texture2D(ID3D11Texture2D),
    Texture3D(ID3D11Texture3D),
}

impl ResourceHandle {
    fn raw(&self) -> *mut std::ffi::c_void {
        match self {
            Self::Buffer(buffer) => Interface::as_raw(buffer),
            Self::Texture1D(texture) => Interface::as_raw(texture),
            Self::Texture2D(texture) => Interface::as_raw(texture),
            Self::Texture3D(texture) => Interface::as_raw(texture),
        }
    }
}

enum ShaderHandle {
    Vertex(ID3D11VertexShader),
    Geometry(ID3D11GeometryShader),
    Hull(ID3D11HullShader),
    Domain(ID3D11DomainShader),
    Pixel(ID3D11PixelShader),
    Compute(ID3D11ComputeShader),
}

impl ShaderHandle {
    fn raw(&self) -> *mut std::ffi::c_void {
        match self {
            Self::Vertex(shader) => Interface::as_raw(shader),
            Self::Geometry(shader) => Interface::as_raw(shader),
            Self::Hull(shader) => Interface::as_raw(shader),
            Self::Domain(shader) => Interface::as_raw(shader),
            Self::Pixel(shader) => Interface::as_raw(shader),
            Self::Compute(shader) => Interface::as_raw(shader),
        }
    }
}

enum QueryHandle {
    Query(ID3D11Query),
    Predicate(ID3D11Predicate),
}

impl QueryHandle {
    fn raw(&self) -> *mut std::ffi::c_void {
        match self {
            Self::Query(query) => Interface::as_raw(query),
            Self::Predicate(predicate) => Interface::as_raw(predicate),
        }
    }
}

enum ViewHandle {
    RenderTarget(ID3D11RenderTargetView),
    DepthStencil(ID3D11DepthStencilView),
    ShaderResource(ID3D11ShaderResourceView),
    UnorderedAccess(ID3D11UnorderedAccessView),
}

enum StateHandle {
    Rasterizer(ID3D11RasterizerState),
    DepthStencil(ID3D11DepthStencilState),
    Blend(ID3D11BlendState),
    Sampler(ID3D11SamplerState),
}

fn create_state_handle(
    device: &ID3D11Device,
    state: &md::StateObject,
) -> Result<StateHandle, String> {
    match state {
        md::StateObject::Rasterizer(desc) => {
            if desc.conservative_raster != 0 {
                let device3 = device
                    .cast::<ID3D11Device3>()
                    .map_err(|error| format!("requires ID3D11Device3: {error}"))?;
                let windows_desc = translate::rasterizer2_to_windows(desc);
                let mut out: Option<ID3D11RasterizerState2> = None;
                unsafe {
                    device3
                        .CreateRasterizerState2(&windows_desc, Some(&mut out))
                        .map_err(|error| format!("CreateRasterizerState2 failed: {error}"))?;
                }
                let state =
                    out.ok_or_else(|| "CreateRasterizerState2 returned no state".to_owned())?;
                let base = state
                    .cast::<ID3D11RasterizerState>()
                    .map_err(|error| format!("rasterizer state cast failed: {error}"))?;
                return Ok(StateHandle::Rasterizer(base));
            }
            if desc.forced_sample_count != 0 {
                let device1 = device
                    .cast::<ID3D11Device1>()
                    .map_err(|error| format!("requires ID3D11Device1: {error}"))?;
                let windows_desc = translate::rasterizer1_to_windows(desc);
                let mut out: Option<ID3D11RasterizerState1> = None;
                unsafe {
                    device1
                        .CreateRasterizerState1(&windows_desc, Some(&mut out))
                        .map_err(|error| format!("CreateRasterizerState1 failed: {error}"))?;
                }
                let state =
                    out.ok_or_else(|| "CreateRasterizerState1 returned no state".to_owned())?;
                let base = state
                    .cast::<ID3D11RasterizerState>()
                    .map_err(|error| format!("rasterizer state cast failed: {error}"))?;
                return Ok(StateHandle::Rasterizer(base));
            }
            let windows_desc = translate::rasterizer_to_windows(desc);
            let mut out: Option<ID3D11RasterizerState> = None;
            unsafe {
                device
                    .CreateRasterizerState(&windows_desc, Some(&mut out))
                    .map_err(|error| format!("CreateRasterizerState failed: {error}"))?;
            }
            Ok(StateHandle::Rasterizer(out.ok_or_else(|| {
                "CreateRasterizerState returned no state".to_owned()
            })?))
        }
        md::StateObject::DepthStencil(desc) => {
            let windows_desc = translate::depth_stencil_state_to_windows(desc);
            let mut out: Option<ID3D11DepthStencilState> = None;
            unsafe {
                device
                    .CreateDepthStencilState(&windows_desc, Some(&mut out))
                    .map_err(|error| format!("CreateDepthStencilState failed: {error}"))?;
            }
            Ok(StateHandle::DepthStencil(out.ok_or_else(|| {
                "CreateDepthStencilState returned no state".to_owned()
            })?))
        }
        md::StateObject::Blend(desc) => {
            let logic_op = desc
                .render_targets
                .iter()
                .any(|target| target.logic_op_enable);
            if logic_op {
                let device1 = device
                    .cast::<ID3D11Device1>()
                    .map_err(|error| format!("requires ID3D11Device1: {error}"))?;
                let windows_desc = translate::blend1_to_windows(desc);
                let mut out: Option<ID3D11BlendState1> = None;
                unsafe {
                    device1
                        .CreateBlendState1(&windows_desc, Some(&mut out))
                        .map_err(|error| format!("CreateBlendState1 failed: {error}"))?;
                }
                let state = out.ok_or_else(|| "CreateBlendState1 returned no state".to_owned())?;
                let base = state
                    .cast::<ID3D11BlendState>()
                    .map_err(|error| format!("blend state cast failed: {error}"))?;
                return Ok(StateHandle::Blend(base));
            }
            let windows_desc = translate::blend_to_windows(desc);
            let mut out: Option<ID3D11BlendState> = None;
            unsafe {
                device
                    .CreateBlendState(&windows_desc, Some(&mut out))
                    .map_err(|error| format!("CreateBlendState failed: {error}"))?;
            }
            Ok(StateHandle::Blend(out.ok_or_else(|| {
                "CreateBlendState returned no state".to_owned()
            })?))
        }
        md::StateObject::Sampler(desc) => {
            let windows_desc = translate::sampler_to_windows(desc);
            let mut out: Option<ID3D11SamplerState> = None;
            unsafe {
                device
                    .CreateSamplerState(&windows_desc, Some(&mut out))
                    .map_err(|error| format!("CreateSamplerState failed: {error}"))?;
            }
            Ok(StateHandle::Sampler(out.ok_or_else(|| {
                "CreateSamplerState returned no state".to_owned()
            })?))
        }
    }
}

fn default_depth_stencil_desc() -> md::DepthStencilDesc {
    md::DepthStencilDesc {
        depth_enable: true,
        depth_write_mask: 1,
        depth_func: 2,
        stencil_enable: false,
        stencil_read_mask: 0xff,
        stencil_write_mask: 0xff,
        front_face: md::StencilOpDesc {
            stencil_fail_op: 1,
            stencil_depth_fail_op: 1,
            stencil_pass_op: 1,
            stencil_func: 8,
        },
        back_face: md::StencilOpDesc {
            stencil_fail_op: 1,
            stencil_depth_fail_op: 1,
            stencil_pass_op: 1,
            stencil_func: 8,
        },
    }
}

fn default_rasterizer_desc() -> md::RasterizerDesc {
    md::RasterizerDesc {
        fill_mode: 3,
        cull_mode: 3,
        front_counter_clockwise: false,
        depth_bias: 0,
        depth_bias_clamp: 0.0,
        slope_scaled_depth_bias: 0.0,
        depth_clip_enable: true,
        scissor_enable: false,
        multisample_enable: true,
        antialiased_line_enable: false,
        forced_sample_count: 0,
        conservative_raster: 0,
    }
}

fn default_blend_desc() -> md::BlendDesc {
    md::BlendDesc {
        alpha_to_coverage_enable: false,
        independent_blend_enable: false,
        render_targets: [md::RenderTargetBlendDesc {
            blend_enable: false,
            src_blend: 2,
            dest_blend: 1,
            blend_op: 1,
            src_blend_alpha: 2,
            dest_blend_alpha: 1,
            blend_op_alpha: 1,
            render_target_write_mask: 0xf,
            logic_op_enable: false,
            logic_op: 0,
        }; 8],
    }
}

#[derive(Clone)]
struct BoundState {
    depth_stencil: Option<ObjectId>,
    rasterizer: Option<ObjectId>,
    blend: Option<ObjectId>,
    blend_factor: [f32; 4],
    sample_mask: u32,
    stencil_ref: u32,
}

impl Default for BoundState {
    fn default() -> Self {
        Self {
            depth_stencil: None,
            rasterizer: None,
            blend: None,
            blend_factor: [1.0; 4],
            sample_mask: u32::MAX,
            stencil_ref: 0,
        }
    }
}

enum AppliedVariant {
    DepthStencil {
        original: *mut c_void,
        stencil_ref: u32,
    },
    Rasterizer {
        original: *mut c_void,
    },
    Blend {
        original: *mut c_void,
        factor: [f32; 4],
        sample_mask: u32,
    },
}

pub(super) struct SceneTrace {
    pub(super) stage: md::ShaderStage,
    pub(super) shader: ObjectId,
    pub(super) alternate: *mut c_void,
    pub(super) uav: ID3D11UnorderedAccessView,
    pub(super) slot: u32,
    pub(super) event: usize,
}

pub(super) struct Scene {
    pub(super) device: ID3D11Device,
    pub(super) context: ID3D11DeviceContext,
    resources: BTreeMap<ObjectId, (md::ResourceDesc, ResourceHandle)>,
    class_linkages: BTreeMap<ObjectId, ID3D11ClassLinkage>,
    class_instances: BTreeMap<ObjectId, ID3D11ClassInstance>,
    shaders: BTreeMap<ObjectId, ShaderHandle>,
    input_layouts: BTreeMap<ObjectId, ID3D11InputLayout>,
    views: BTreeMap<ObjectId, ViewHandle>,
    states: BTreeMap<ObjectId, StateHandle>,
    queries: BTreeMap<ObjectId, QueryHandle>,
    counters: BTreeMap<ObjectId, ID3D11Counter>,
    context_states: BTreeMap<ObjectId, ID3DDeviceContextState>,
    fences: BTreeMap<ObjectId, ID3D11Fence>,
    command_lists: BTreeMap<ObjectId, ID3D11CommandList>,
    deferred_contexts: BTreeMap<u32, ID3D11DeviceContext>,
    info_queue: Option<ID3D11InfoQueue>,
    bound: BoundState,
    variant_states: Vec<StateHandle>,
    pub(super) trace: Option<SceneTrace>,
}

impl Scene {
    pub(super) fn new(capture: &Capture, validate: bool) -> Result<Self, Error> {
        let feature_level = capture
            .device
            .as_ref()
            .map(|device| device.feature_level)
            .or_else(|| capture.info.as_ref().map(|info| info.feature_level))
            .unwrap_or(0xb000);
        let levels = [D3D_FEATURE_LEVEL(feature_level as i32)];
        let flags = if validate {
            D3D11_CREATE_DEVICE_DEBUG
        } else {
            D3D11_CREATE_DEVICE_FLAG(0)
        };
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut chosen = D3D_FEATURE_LEVEL(0);
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut chosen),
                Some(&mut context),
            )
        }
        .map_err(|error| windows_error(format!("Direct3D 11 device creation failed: {error}")))?;
        let device = device.ok_or_else(|| windows_error("Direct3D 11 created no device"))?;
        let context =
            context.ok_or_else(|| windows_error("Direct3D 11 created no immediate context"))?;
        let info_queue = if validate {
            let queue = device.cast::<ID3D11InfoQueue>().map_err(|error| {
                windows_error(format!("Direct3D 11 info queue is unavailable: {error}"))
            })?;
            unsafe { queue.ClearStoredMessages() };
            Some(queue)
        } else {
            None
        };
        let mut scene = Self {
            device,
            context,
            resources: BTreeMap::new(),
            class_linkages: BTreeMap::new(),
            class_instances: BTreeMap::new(),
            shaders: BTreeMap::new(),
            input_layouts: BTreeMap::new(),
            views: BTreeMap::new(),
            states: BTreeMap::new(),
            queries: BTreeMap::new(),
            counters: BTreeMap::new(),
            context_states: BTreeMap::new(),
            fences: BTreeMap::new(),
            command_lists: BTreeMap::new(),
            deferred_contexts: BTreeMap::new(),
            info_queue,
            bound: BoundState::default(),
            variant_states: Vec::new(),
            trace: None,
        };
        scene.create_resources(capture)?;
        scene.create_class_linkages(capture)?;
        scene.create_shaders(capture)?;
        scene.create_input_layouts(capture)?;
        scene.create_states(capture)?;
        scene.create_views(capture)?;
        scene.create_queries(capture)?;
        scene.create_counters(capture)?;
        scene.create_context_states(capture)?;
        scene.create_fences(capture)?;
        Ok(scene)
    }

    fn create_resources(&mut self, capture: &Capture) -> Result<(), Error> {
        for (&id, entry) in &capture.resources {
            let replay_desc = replay_resource_desc(&entry.resource);
            let reserve = match &replay_desc.kind {
                md::ResourceKind::Buffer(desc) => {
                    let windows_desc = translate::buffer_desc_to_windows(desc);
                    let initial_data =
                        entry
                            .resource
                            .initial
                            .as_ref()
                            .map(|data| D3D11_SUBRESOURCE_DATA {
                                pSysMem: data.as_ptr().cast(),
                                SysMemPitch: 0,
                                SysMemSlicePitch: 0,
                            });
                    let mut buffer: Option<ID3D11Buffer> = None;
                    unsafe {
                        self.device
                            .CreateBuffer(
                                &windows_desc,
                                initial_data.as_ref().map(|data| data as *const _),
                                Some(&mut buffer),
                            )
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateBuffer for resource {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ResourceHandle::Buffer(buffer.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 CreateBuffer returned no resource {}",
                            id.raw()
                        ))
                    })?)
                }
                md::ResourceKind::Texture1D(desc) => {
                    let windows_desc = translate::texture1d_desc_to_windows(desc);
                    let subresources = match &entry.resource.initial {
                        Some(data) => {
                            let kind = md::ResourceKind::Texture1D(*desc);
                            let slices = crate::d3d11::resource_slices(&kind, data)
                                .map_err(windows_error)?;
                            slices
                                .into_iter()
                                .map(|(layout, bytes)| D3D11_SUBRESOURCE_DATA {
                                    pSysMem: bytes.as_ptr().cast(),
                                    SysMemPitch: layout.row_bytes,
                                    SysMemSlicePitch: layout.len as u32,
                                })
                                .collect::<Vec<_>>()
                        }
                        None => Vec::new(),
                    };
                    let mut texture: Option<ID3D11Texture1D> = None;
                    unsafe {
                        self.device
                            .CreateTexture1D(
                                &windows_desc,
                                if subresources.is_empty() {
                                    None
                                } else {
                                    Some(subresources.as_ptr())
                                },
                                Some(&mut texture),
                            )
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateTexture1D for resource {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ResourceHandle::Texture1D(texture.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 CreateTexture1D returned no resource {}",
                            id.raw()
                        ))
                    })?)
                }
                md::ResourceKind::Texture2D(desc) => {
                    let mut windows_desc = translate::texture2d_desc_to_windows(desc);
                    if desc.sample_count > 1 {
                        msaa::adjust_creation_desc(&mut windows_desc);
                    }
                    let mut planar_buffers: Vec<Vec<u8>> = Vec::new();
                    let subresources = match &entry.resource.initial {
                        Some(data) if desc.sample_count <= 1 => {
                            let kind = md::ResourceKind::Texture2D(*desc);
                            if let Some(layout) = planar_layout(&kind).map_err(windows_error)? {
                                let pitch = layout.native_pitch().map_err(windows_error)?;
                                let size =
                                    layout.native_layer_size(pitch).map_err(windows_error)?;
                                for layer in 0..layout.layers {
                                    let mut memory = vec![0u8; size];
                                    layout
                                        .unpack_layer(layer, data, pitch, &mut memory)
                                        .map_err(windows_error)?;
                                    planar_buffers.push(memory);
                                }
                                planar_buffers
                                    .iter()
                                    .map(|memory| D3D11_SUBRESOURCE_DATA {
                                        pSysMem: memory.as_ptr().cast(),
                                        SysMemPitch: pitch,
                                        SysMemSlicePitch: 0,
                                    })
                                    .collect::<Vec<_>>()
                            } else {
                                let slices = crate::d3d11::resource_slices(&kind, data)
                                    .map_err(windows_error)?;
                                slices
                                    .into_iter()
                                    .map(|(layout, bytes)| D3D11_SUBRESOURCE_DATA {
                                        pSysMem: bytes.as_ptr().cast(),
                                        SysMemPitch: layout.row_bytes,
                                        SysMemSlicePitch: layout.len as u32,
                                    })
                                    .collect::<Vec<_>>()
                            }
                        }
                        _ => Vec::new(),
                    };
                    let mut texture: Option<ID3D11Texture2D> = None;
                    let create_result = unsafe {
                        self.device.CreateTexture2D(
                            &windows_desc,
                            if subresources.is_empty() {
                                None
                            } else {
                                Some(subresources.as_ptr())
                            },
                            Some(&mut texture),
                        )
                    };
                    drop(subresources);
                    drop(planar_buffers);
                    create_result.map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CreateTexture2D for resource {} failed: {error}",
                            id.raw()
                        ))
                    })?;
                    ResourceHandle::Texture2D(texture.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 CreateTexture2D returned no resource {}",
                            id.raw()
                        ))
                    })?)
                }
                md::ResourceKind::Texture3D(desc) => {
                    let windows_desc = translate::texture3d_desc_to_windows(desc);
                    let subresources = match &entry.resource.initial {
                        Some(data) => {
                            let kind = md::ResourceKind::Texture3D(*desc);
                            let slices = crate::d3d11::resource_slices(&kind, data)
                                .map_err(windows_error)?;
                            slices
                                .into_iter()
                                .map(|(layout, bytes)| D3D11_SUBRESOURCE_DATA {
                                    pSysMem: bytes.as_ptr().cast(),
                                    SysMemPitch: layout.row_bytes,
                                    SysMemSlicePitch: layout.row_bytes * layout.rows,
                                })
                                .collect::<Vec<_>>()
                        }
                        None => Vec::new(),
                    };
                    let mut texture: Option<ID3D11Texture3D> = None;
                    unsafe {
                        self.device
                            .CreateTexture3D(
                                &windows_desc,
                                if subresources.is_empty() {
                                    None
                                } else {
                                    Some(subresources.as_ptr())
                                },
                                Some(&mut texture),
                            )
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateTexture3D for resource {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ResourceHandle::Texture3D(texture.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 CreateTexture3D returned no resource {}",
                            id.raw()
                        ))
                    })?)
                }
            };
            self.resources.insert(id, (entry.resource.clone(), reserve));
        }
        Ok(())
    }

    fn create_class_linkages(&mut self, capture: &Capture) -> Result<(), Error> {
        for &id in &capture.class_linkages {
            let linkage = unsafe { self.device.CreateClassLinkage() }.map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 CreateClassLinkage for linkage {} failed: {error}",
                    id.raw()
                ))
            })?;
            self.class_linkages.insert(id, linkage);
        }
        for (&id, (linkage_id, desc)) in &capture.class_instances {
            let linkage = self.class_linkages.get(linkage_id).ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 class instance {} names missing linkage {}",
                    id.raw(),
                    linkage_id.raw()
                ))
            })?;
            let instance = match desc {
                md::ClassInstanceDesc::Named { name, index } => {
                    let name = CString::new(name.as_str()).map_err(|_| {
                        windows_error(format!(
                            "Direct3D 11 class instance {} has an embedded NUL in its name",
                            id.raw()
                        ))
                    })?;
                    unsafe {
                        linkage
                            .GetClassInstance(PCSTR(name.as_ptr().cast()), *index)
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 GetClassInstance for instance {} failed: {error}",
                                    id.raw()
                                ))
                            })?
                    }
                }
                md::ClassInstanceDesc::Created {
                    name,
                    constant_buffer_offset,
                    constant_vector_offset,
                    texture_offset,
                    sampler_offset,
                } => {
                    let name = CString::new(name.as_str()).map_err(|_| {
                        windows_error(format!(
                            "Direct3D 11 class instance {} has an embedded NUL in its name",
                            id.raw()
                        ))
                    })?;
                    unsafe {
                        linkage
                            .CreateClassInstance(
                                PCSTR(name.as_ptr().cast()),
                                *constant_buffer_offset,
                                *constant_vector_offset,
                                *texture_offset,
                                *sampler_offset,
                            )
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateClassInstance for instance {} failed: {error}",
                                    id.raw()
                                ))
                            })?
                    }
                }
            };
            self.class_instances.insert(id, instance);
        }
        Ok(())
    }

    fn class_linkage(&self, id: ObjectId) -> Result<ID3D11ClassLinkage, Error> {
        self.class_linkages.get(&id).cloned().ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 class linkage {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn class_instance_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        self.class_instances
            .get(&id)
            .map(Interface::as_raw)
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 class instance {} is missing in replay",
                    id.raw()
                ))
            })
    }

    fn create_shaders(&mut self, capture: &Capture) -> Result<(), Error> {
        for (&id, shader) in &capture.shaders {
            let linkage = match shader.class_linkage {
                Some(linkage) => Some(self.class_linkage(linkage)?),
                None => None,
            };
            let handle = match shader.stage {
                md::ShaderStage::Vertex => {
                    let mut out: Option<ID3D11VertexShader> = None;
                    unsafe {
                        self.device
                            .CreateVertexShader(&shader.bytecode, linkage.as_ref(), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateVertexShader for shader {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ShaderHandle::Vertex(out.ok_or_else(|| {
                        windows_error(format!("Direct3D 11 created no vertex shader {}", id.raw()))
                    })?)
                }
                md::ShaderStage::Geometry => {
                    let mut out: Option<ID3D11GeometryShader> = None;
                    if let Some(declaration) = &shader.stream_output {
                        let names: Vec<CString> = declaration
                            .elements
                            .iter()
                            .map(|element| {
                                CString::new(element.semantic_name.as_str()).map_err(|_| {
                                    windows_error(format!(
                                        "Direct3D 11 geometry shader {} has an embedded NUL in a stream output semantic",
                                        id.raw()
                                    ))
                                })
                            })
                            .collect::<Result<_, _>>()?;
                        let elements: Vec<D3D11_SO_DECLARATION_ENTRY> = declaration
                            .elements
                            .iter()
                            .zip(names.iter())
                            .map(|(element, name)| D3D11_SO_DECLARATION_ENTRY {
                                Stream: element.stream,
                                SemanticName: PCSTR(name.as_ptr().cast()),
                                SemanticIndex: element.semantic_index,
                                StartComponent: element.start_component,
                                ComponentCount: element.component_count,
                                OutputSlot: element.output_slot,
                            })
                            .collect();
                        unsafe {
                            self.device
                                .CreateGeometryShaderWithStreamOutput(
                                    &shader.bytecode,
                                    if elements.is_empty() {
                                        None
                                    } else {
                                        Some(&elements)
                                    },
                                    if declaration.strides.is_empty() {
                                        None
                                    } else {
                                        Some(&declaration.strides)
                                    },
                                    declaration.rasterized_stream,
                                    linkage.as_ref(),
                                    Some(&mut out),
                                )
                                .map_err(|error| {
                                    windows_error(format!(
                                        "Direct3D 11 CreateGeometryShaderWithStreamOutput for shader {} failed: {error}",
                                        id.raw()
                                    ))
                                })?;
                        }
                    } else {
                        unsafe {
                            self.device
                                .CreateGeometryShader(
                                    &shader.bytecode,
                                    linkage.as_ref(),
                                    Some(&mut out),
                                )
                                .map_err(|error| {
                                    windows_error(format!(
                                        "Direct3D 11 CreateGeometryShader for shader {} failed: {error}",
                                        id.raw()
                                    ))
                                })?;
                        }
                    }
                    ShaderHandle::Geometry(out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no geometry shader {}",
                            id.raw()
                        ))
                    })?)
                }
                md::ShaderStage::Hull => {
                    let mut out: Option<ID3D11HullShader> = None;
                    unsafe {
                        self.device
                            .CreateHullShader(&shader.bytecode, linkage.as_ref(), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateHullShader for shader {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ShaderHandle::Hull(out.ok_or_else(|| {
                        windows_error(format!("Direct3D 11 created no hull shader {}", id.raw()))
                    })?)
                }
                md::ShaderStage::Domain => {
                    let mut out: Option<ID3D11DomainShader> = None;
                    unsafe {
                        self.device
                            .CreateDomainShader(&shader.bytecode, linkage.as_ref(), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateDomainShader for shader {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ShaderHandle::Domain(out.ok_or_else(|| {
                        windows_error(format!("Direct3D 11 created no domain shader {}", id.raw()))
                    })?)
                }
                md::ShaderStage::Pixel => {
                    let mut out: Option<ID3D11PixelShader> = None;
                    unsafe {
                        self.device
                            .CreatePixelShader(&shader.bytecode, linkage.as_ref(), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreatePixelShader for shader {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ShaderHandle::Pixel(out.ok_or_else(|| {
                        windows_error(format!("Direct3D 11 created no pixel shader {}", id.raw()))
                    })?)
                }
                md::ShaderStage::Compute => {
                    let mut out: Option<ID3D11ComputeShader> = None;
                    unsafe {
                        self.device
                            .CreateComputeShader(&shader.bytecode, linkage.as_ref(), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateComputeShader for shader {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ShaderHandle::Compute(out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no compute shader {}",
                            id.raw()
                        ))
                    })?)
                }
            };
            self.shaders.insert(id, handle);
        }
        Ok(())
    }

    fn create_input_layouts(&mut self, capture: &Capture) -> Result<(), Error> {
        for (&id, layout) in &capture.input_layouts {
            let names: Vec<CString> = layout
                .elements
                .iter()
                .map(|element| {
                    CString::new(element.semantic_name.as_str()).map_err(|_| {
                        windows_error(format!(
                            "Direct3D 11 input layout {} has an embedded NUL in a semantic name",
                            id.raw()
                        ))
                    })
                })
                .collect::<Result<_, _>>()?;
            let elements: Vec<D3D11_INPUT_ELEMENT_DESC> = layout
                .elements
                .iter()
                .zip(names.iter())
                .map(|(element, name)| D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(name.as_ptr().cast()),
                    SemanticIndex: element.semantic_index,
                    Format: DXGI_FORMAT(element.format as i32),
                    InputSlot: element.input_slot,
                    AlignedByteOffset: element.aligned_byte_offset,
                    InputSlotClass: D3D11_INPUT_CLASSIFICATION(element.input_slot_class as i32),
                    InstanceDataStepRate: element.instance_data_step_rate,
                })
                .collect();
            let mut out: Option<ID3D11InputLayout> = None;
            unsafe {
                self.device
                    .CreateInputLayout(&elements, &layout.shader_bytecode, Some(&mut out))
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CreateInputLayout for layout {} failed: {error}",
                            id.raw()
                        ))
                    })?;
            }
            self.input_layouts.insert(
                id,
                out.ok_or_else(|| {
                    windows_error(format!("Direct3D 11 created no input layout {}", id.raw()))
                })?,
            );
        }
        Ok(())
    }

    fn create_states(&mut self, capture: &Capture) -> Result<(), Error> {
        for (&id, state) in &capture.states {
            let handle = create_state_handle(&self.device, state).map_err(|message| {
                windows_error(format!("Direct3D 11 state {}: {message}", id.raw()))
            })?;
            self.states.insert(id, handle);
        }
        Ok(())
    }

    fn create_queries(&mut self, capture: &Capture) -> Result<(), Error> {
        for (&id, (desc, predicate)) in &capture.queries {
            let query_desc = D3D11_QUERY_DESC {
                Query: D3D11_QUERY(desc.query as i32),
                MiscFlags: desc.misc_flags,
            };
            let handle = if *predicate {
                let mut out: Option<ID3D11Predicate> = None;
                unsafe {
                    self.device
                        .CreatePredicate(&query_desc, Some(&mut out))
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 CreatePredicate for predicate {} failed: {error}",
                                id.raw()
                            ))
                        })?;
                }
                QueryHandle::Predicate(out.ok_or_else(|| {
                    windows_error(format!("Direct3D 11 created no predicate {}", id.raw()))
                })?)
            } else if desc.context_type != 0 {
                let device = self.device.cast::<ID3D11Device3>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 query {} requires ID3D11Device3: {error}",
                        id.raw()
                    ))
                })?;
                let desc1 = D3D11_QUERY_DESC1 {
                    Query: D3D11_QUERY(desc.query as i32),
                    MiscFlags: desc.misc_flags,
                    ContextType: D3D11_CONTEXT_TYPE(desc.context_type as i32),
                };
                let mut out: Option<ID3D11Query1> = None;
                unsafe {
                    device
                        .CreateQuery1(&desc1, Some(&mut out))
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 CreateQuery1 for query {} failed: {error}",
                                id.raw()
                            ))
                        })?;
                }
                let query = out.ok_or_else(|| {
                    windows_error(format!("Direct3D 11 created no query {}", id.raw()))
                })?;
                QueryHandle::Query(query.cast::<ID3D11Query>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 query {} cast failed: {error}",
                        id.raw()
                    ))
                })?)
            } else {
                let mut out: Option<ID3D11Query> = None;
                unsafe {
                    self.device
                        .CreateQuery(&query_desc, Some(&mut out))
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 CreateQuery for query {} failed: {error}",
                                id.raw()
                            ))
                        })?;
                }
                QueryHandle::Query(out.ok_or_else(|| {
                    windows_error(format!("Direct3D 11 created no query {}", id.raw()))
                })?)
            };
            self.queries.insert(id, handle);
        }
        Ok(())
    }

    fn create_counters(&mut self, capture: &Capture) -> Result<(), Error> {
        let device_raw = Interface::as_raw(&self.device);
        let vtable = unsafe { &**(device_raw as *const *const ID3D11Device_Vtbl) };
        for (&id, desc) in &capture.counters {
            let raw_desc = D3D11_COUNTER_DESC {
                Counter: D3D11_COUNTER(desc.counter as i32),
                MiscFlags: desc.misc_flags,
            };
            let mut raw: *mut c_void = std::ptr::null_mut();
            let result = unsafe { (vtable.CreateCounter)(device_raw, &raw_desc, &mut raw) };
            if result.0 < 0 || raw.is_null() {
                return Err(windows_error(format!(
                    "Direct3D 11 CreateCounter for counter {} failed with 0x{:08x}",
                    id.raw(),
                    result.0
                )));
            }
            self.counters
                .insert(id, unsafe { ID3D11Counter::from_raw(raw) });
        }
        Ok(())
    }

    fn create_context_states(&mut self, capture: &Capture) -> Result<(), Error> {
        let device_raw = Interface::as_raw(&self.device);
        let vtable = unsafe { &**(device_raw as *const *const ID3D11Device1_Vtbl) };
        for (&id, desc) in &capture.context_states {
            let levels: Vec<D3D_FEATURE_LEVEL> = desc
                .feature_levels
                .iter()
                .map(|level| D3D_FEATURE_LEVEL(*level as i32))
                .collect();
            if levels.is_empty() {
                return Err(windows_error(format!(
                    "Direct3D 11 context state {} has no feature levels",
                    id.raw()
                )));
            }
            let emulated = desc.emulated_interface.map(|bytes| {
                let guid: GUID = unsafe { std::mem::transmute::<[u8; 16], GUID>(bytes) };
                guid
            });
            let mut chosen = D3D_FEATURE_LEVEL(0);
            let mut raw: *mut c_void = std::ptr::null_mut();
            let result = unsafe {
                (vtable.CreateDeviceContextState)(
                    device_raw,
                    desc.flags,
                    levels.as_ptr(),
                    levels.len() as u32,
                    desc.sdk_version,
                    emulated
                        .as_ref()
                        .map_or(std::ptr::null(), |guid| guid as *const GUID),
                    &mut chosen,
                    &mut raw,
                )
            };
            if result.0 < 0 || raw.is_null() {
                return Err(windows_error(format!(
                    "Direct3D 11 CreateDeviceContextState for state {} failed with 0x{:08x}",
                    id.raw(),
                    result.0
                )));
            }
            self.context_states
                .insert(id, unsafe { ID3DDeviceContextState::from_raw(raw) });
        }
        Ok(())
    }

    fn create_fences(&mut self, capture: &Capture) -> Result<(), Error> {
        let device_raw = Interface::as_raw(&self.device);
        let vtable = unsafe { &**(device_raw as *const *const ID3D11Device5_Vtbl) };
        for (&id, desc) in &capture.fences {
            let flags = desc.flags
                & !(D3D11_FENCE_FLAG_SHARED.0 as u32
                    | D3D11_FENCE_FLAG_SHARED_CROSS_ADAPTER.0 as u32);
            let mut raw: *mut c_void = std::ptr::null_mut();
            let result = unsafe {
                (vtable.CreateFence)(
                    device_raw,
                    desc.initial_value,
                    D3D11_FENCE_FLAG(flags as i32),
                    &ID3D11Fence::IID,
                    &mut raw,
                )
            };
            if result.0 < 0 || raw.is_null() {
                return Err(windows_error(format!(
                    "Direct3D 11 CreateFence for fence {} failed with 0x{:08x}",
                    id.raw(),
                    result.0
                )));
            }
            self.fences
                .insert(id, unsafe { ID3D11Fence::from_raw(raw) });
        }
        Ok(())
    }

    fn resource_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        self.resources
            .get(&id)
            .map(|(_, handle)| handle.raw())
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 resource {} is missing in replay",
                    id.raw()
                ))
            })
    }

    fn descriptor(&self, id: ObjectId) -> Result<&md::ResourceDesc, Error> {
        self.resources
            .get(&id)
            .map(|(desc, _)| desc)
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 resource {} is missing in replay",
                    id.raw()
                ))
            })
    }

    fn shader_raw(
        &self,
        id: ObjectId,
        stage: md::ShaderStage,
    ) -> Result<*mut std::ffi::c_void, Error> {
        let shader = self.shaders.get(&id).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 shader {} is missing in replay",
                id.raw()
            ))
        })?;
        let matches = matches!(
            (shader, stage),
            (ShaderHandle::Vertex(_), md::ShaderStage::Vertex)
                | (ShaderHandle::Geometry(_), md::ShaderStage::Geometry)
                | (ShaderHandle::Hull(_), md::ShaderStage::Hull)
                | (ShaderHandle::Domain(_), md::ShaderStage::Domain)
                | (ShaderHandle::Pixel(_), md::ShaderStage::Pixel)
                | (ShaderHandle::Compute(_), md::ShaderStage::Compute)
        );
        if !matches {
            return Err(windows_error(format!(
                "Direct3D 11 shader {} does not match stage {}",
                id.raw(),
                stage.name()
            )));
        }
        Ok(shader.raw())
    }

    fn rtv_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.views.get(&id) {
            Some(ViewHandle::RenderTarget(view)) => Ok(Interface::as_raw(view)),
            _ => Err(windows_error(format!(
                "Direct3D 11 render target view {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn dsv_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.views.get(&id) {
            Some(ViewHandle::DepthStencil(view)) => Ok(Interface::as_raw(view)),
            _ => Err(windows_error(format!(
                "Direct3D 11 depth stencil view {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn srv_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.views.get(&id) {
            Some(ViewHandle::ShaderResource(view)) => Ok(Interface::as_raw(view)),
            _ => Err(windows_error(format!(
                "Direct3D 11 shader resource view {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn uav_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.views.get(&id) {
            Some(ViewHandle::UnorderedAccess(view)) => Ok(Interface::as_raw(view)),
            _ => Err(windows_error(format!(
                "Direct3D 11 unordered access view {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn view_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.views.get(&id) {
            Some(ViewHandle::RenderTarget(view)) => Ok(Interface::as_raw(view)),
            Some(ViewHandle::DepthStencil(view)) => Ok(Interface::as_raw(view)),
            Some(ViewHandle::ShaderResource(view)) => Ok(Interface::as_raw(view)),
            Some(ViewHandle::UnorderedAccess(view)) => Ok(Interface::as_raw(view)),
            None => Err(windows_error(format!(
                "Direct3D 11 view {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn query_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        if let Some(query) = self.queries.get(&id) {
            return Ok(query.raw());
        }
        if let Some(counter) = self.counters.get(&id) {
            return Ok(Interface::as_raw(counter));
        }
        Err(windows_error(format!(
            "Direct3D 11 query {} is missing in replay",
            id.raw()
        )))
    }

    fn predicate_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.queries.get(&id) {
            Some(QueryHandle::Predicate(predicate)) => Ok(Interface::as_raw(predicate)),
            _ => Err(windows_error(format!(
                "Direct3D 11 predicate {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn fence_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        self.fences.get(&id).map(Interface::as_raw).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 fence {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn context_state_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        self.context_states
            .get(&id)
            .map(Interface::as_raw)
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 context state {} is missing in replay",
                    id.raw()
                ))
            })
    }

    fn child_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        if self.resources.contains_key(&id) {
            return self.resource_raw(id);
        }
        if self.views.contains_key(&id) {
            return self.view_raw(id);
        }
        Err(windows_error(format!(
            "Direct3D 11 object {} is missing in replay",
            id.raw()
        )))
    }

    fn apply_tile_update(&self, update: &md::TileMappingUpdate) -> Result<(), Error> {
        let context2 = self
            .context
            .cast::<ID3D11DeviceContext2>()
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 tile mappings require ID3D11DeviceContext2: {error}"
                ))
            })?;
        let raw = Interface::as_raw(&context2);
        let vtable = unsafe { &**(raw as *const *const ID3D11DeviceContext2_Vtbl) };
        let resource = self.resource_raw(update.resource)?;
        let tile_pool = match update.tile_pool {
            Some(id) => self.resource_raw(id)?,
            None => std::ptr::null_mut(),
        };
        let regions: Vec<D3D11_TILED_RESOURCE_COORDINATE> = update
            .regions
            .iter()
            .map(|region| tile_coordinate_to_windows(&region.start))
            .collect();
        let sizes: Vec<D3D11_TILE_REGION_SIZE> = update
            .regions
            .iter()
            .map(|region| tile_region_to_windows(&region.size))
            .collect();
        let flags: Vec<u32> = update.ranges.iter().map(|range| range.flags).collect();
        let offsets: Vec<u32> = update
            .ranges
            .iter()
            .map(|range| range.tile_pool_start_offset)
            .collect();
        let counts: Vec<u32> = update.ranges.iter().map(|range| range.tile_count).collect();
        let result = unsafe {
            (vtable.UpdateTileMappings)(
                raw,
                resource,
                update.regions.len() as u32,
                if regions.is_empty() {
                    std::ptr::null()
                } else {
                    regions.as_ptr()
                },
                if sizes.is_empty() {
                    std::ptr::null()
                } else {
                    sizes.as_ptr()
                },
                tile_pool,
                update.ranges.len() as u32,
                if flags.is_empty() {
                    std::ptr::null()
                } else {
                    flags.as_ptr()
                },
                if offsets.is_empty() {
                    std::ptr::null()
                } else {
                    offsets.as_ptr()
                },
                if counts.is_empty() {
                    std::ptr::null()
                } else {
                    counts.as_ptr()
                },
                update.flags,
            )
        };
        if result.0 < 0 {
            return Err(windows_error(format!(
                "Direct3D 11 UpdateTileMappings failed with 0x{:08x}",
                result.0
            )));
        }
        Ok(())
    }

    fn apply_tile_copy(&self, copy: &md::TileMappingCopy) -> Result<(), Error> {
        let context2 = self
            .context
            .cast::<ID3D11DeviceContext2>()
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 tile mappings require ID3D11DeviceContext2: {error}"
                ))
            })?;
        let raw = Interface::as_raw(&context2);
        let vtable = unsafe { &**(raw as *const *const ID3D11DeviceContext2_Vtbl) };
        let destination = self.resource_raw(copy.destination)?;
        let source = self.resource_raw(copy.source)?;
        let destination_coordinate = tile_coordinate_to_windows(&copy.destination_coordinate);
        let source_coordinate = tile_coordinate_to_windows(&copy.source_coordinate);
        let region = tile_region_to_windows(&copy.region_size);
        let result = unsafe {
            (vtable.CopyTileMappings)(
                raw,
                destination,
                &destination_coordinate,
                source,
                &source_coordinate,
                &region,
                copy.flags,
            )
        };
        if result.0 < 0 {
            return Err(windows_error(format!(
                "Direct3D 11 CopyTileMappings failed with 0x{:08x}",
                result.0
            )));
        }
        Ok(())
    }

    pub(super) fn apply_initial_tile_mappings(
        &self,
        capture: &Capture,
        frame: u32,
    ) -> Result<(), Error> {
        for (record_frame, operation) in &capture.tile_mappings {
            if *record_frame >= frame {
                continue;
            }
            match operation {
                md::TileMappingOperation::Update(update) => self.apply_tile_update(update)?,
                md::TileMappingOperation::Copy(copy) => self.apply_tile_copy(copy)?,
            }
        }
        Ok(())
    }

    fn blend_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.states.get(&id) {
            Some(StateHandle::Blend(state)) => Ok(Interface::as_raw(state)),
            _ => Err(windows_error(format!(
                "Direct3D 11 blend state {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn depth_stencil_state_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.states.get(&id) {
            Some(StateHandle::DepthStencil(state)) => Ok(Interface::as_raw(state)),
            _ => Err(windows_error(format!(
                "Direct3D 11 depth stencil state {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn rasterizer_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.states.get(&id) {
            Some(StateHandle::Rasterizer(state)) => Ok(Interface::as_raw(state)),
            _ => Err(windows_error(format!(
                "Direct3D 11 rasterizer state {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn sampler_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        match self.states.get(&id) {
            Some(StateHandle::Sampler(state)) => Ok(Interface::as_raw(state)),
            _ => Err(windows_error(format!(
                "Direct3D 11 sampler state {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn input_layout_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
        self.input_layouts
            .get(&id)
            .map(Interface::as_raw)
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 input layout {} is missing in replay",
                    id.raw()
                ))
            })
    }

    fn create_views(&mut self, capture: &Capture) -> Result<(), Error> {
        for (&id, view) in &capture.views {
            let resource_raw = self.resource_raw(view.resource)?;
            let resource = ManuallyDrop::new(unsafe { ID3D11Resource::from_raw(resource_raw) });
            let windows = translate::view_to_windows(view).map_err(windows_error)?;
            let handle = match windows {
                translate::WindowsViewDesc::RenderTarget1(desc) => {
                    let device = self.device.cast::<ID3D11Device3>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 view {} with plane slice requires ID3D11Device3: {error}",
                            id.raw()
                        ))
                    })?;
                    let mut out: Option<ID3D11RenderTargetView1> = None;
                    unsafe {
                        device
                            .CreateRenderTargetView1(&*resource, Some(&desc), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateRenderTargetView1 for view {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    let view = out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no render target view {}",
                            id.raw()
                        ))
                    })?;
                    ViewHandle::RenderTarget(view.cast().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 render target view {} cast failed: {error}",
                            id.raw()
                        ))
                    })?)
                }
                translate::WindowsViewDesc::ShaderResource1(desc) => {
                    let device = self.device.cast::<ID3D11Device3>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 view {} with plane slice requires ID3D11Device3: {error}",
                            id.raw()
                        ))
                    })?;
                    let mut out: Option<ID3D11ShaderResourceView1> = None;
                    unsafe {
                        device
                            .CreateShaderResourceView1(&*resource, Some(&desc), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateShaderResourceView1 for view {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    let view = out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no shader resource view {}",
                            id.raw()
                        ))
                    })?;
                    ViewHandle::ShaderResource(view.cast().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 shader resource view {} cast failed: {error}",
                            id.raw()
                        ))
                    })?)
                }
                translate::WindowsViewDesc::UnorderedAccess1(desc) => {
                    let device = self.device.cast::<ID3D11Device3>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 view {} with plane slice requires ID3D11Device3: {error}",
                            id.raw()
                        ))
                    })?;
                    let mut out: Option<ID3D11UnorderedAccessView1> = None;
                    unsafe {
                        device
                            .CreateUnorderedAccessView1(&*resource, Some(&desc), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateUnorderedAccessView1 for view {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    let view = out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no unordered access view {}",
                            id.raw()
                        ))
                    })?;
                    ViewHandle::UnorderedAccess(view.cast().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 unordered access view {} cast failed: {error}",
                            id.raw()
                        ))
                    })?)
                }
                translate::WindowsViewDesc::RenderTarget(desc) => {
                    let mut out: Option<ID3D11RenderTargetView> = None;
                    unsafe {
                        self.device
                            .CreateRenderTargetView(&*resource, Some(&desc), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateRenderTargetView for view {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ViewHandle::RenderTarget(out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no render target view {}",
                            id.raw()
                        ))
                    })?)
                }
                translate::WindowsViewDesc::DepthStencil(desc) => {
                    let mut out: Option<ID3D11DepthStencilView> = None;
                    unsafe {
                        self.device
                            .CreateDepthStencilView(&*resource, Some(&desc), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateDepthStencilView for view {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ViewHandle::DepthStencil(out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no depth stencil view {}",
                            id.raw()
                        ))
                    })?)
                }
                translate::WindowsViewDesc::ShaderResource(desc) => {
                    let mut out: Option<ID3D11ShaderResourceView> = None;
                    unsafe {
                        self.device
                            .CreateShaderResourceView(&*resource, Some(&desc), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateShaderResourceView for view {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ViewHandle::ShaderResource(out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no shader resource view {}",
                            id.raw()
                        ))
                    })?)
                }
                translate::WindowsViewDesc::UnorderedAccess(desc) => {
                    let mut out: Option<ID3D11UnorderedAccessView> = None;
                    unsafe {
                        self.device
                            .CreateUnorderedAccessView(&*resource, Some(&desc), Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateUnorderedAccessView for view {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ViewHandle::UnorderedAccess(out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no unordered access view {}",
                            id.raw()
                        ))
                    })?)
                }
            };
            self.views.insert(id, handle);
        }
        Ok(())
    }

    pub(super) fn upload_start(&self, capture: &Capture, frame: u32) -> Result<(), Error> {
        for (&(candidate, resource, stage), data) in &capture.contents {
            if candidate != frame || stage != lampas_model::ContentStage::Start {
                continue;
            }
            let desc = self.descriptor(resource)?;
            if !content::content_readable(desc) {
                continue;
            }
            let raw = self.resource_raw(resource)?;
            unsafe { content::write_contents(&self.device, &self.context, raw, desc, data) }
                .map_err(|message| {
                    windows_error(format!("Direct3D 11 start content failed: {message}"))
                })?;
        }
        Ok(())
    }

    fn deferred_context(&mut self, origin: u32) -> Result<ID3D11DeviceContext, Error> {
        if let Some(context) = self.deferred_contexts.get(&origin) {
            return Ok(context.clone());
        }
        let mut out: Option<ID3D11DeviceContext> = None;
        unsafe {
            self.device
                .CreateDeferredContext(0, Some(&mut out))
                .map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 CreateDeferredContext for replay failed: {error}"
                    ))
                })?;
        }
        let context = out.ok_or_else(|| {
            windows_error("Direct3D 11 CreateDeferredContext returned no context")
        })?;
        self.deferred_contexts.insert(origin, context.clone());
        Ok(context)
    }

    fn materialize_command_list(
        &mut self,
        capture: &Capture,
        target: ObjectId,
    ) -> Result<ID3D11CommandList, Error> {
        if let Some(list) = self.command_lists.get(&target) {
            return Ok(list.clone());
        }
        let definition = capture.command_lists.get(&target).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 command list {} is missing in capture",
                target.raw()
            ))
        })?;
        let origin = definition.origin;
        let mut pending: Vec<ObjectId> = capture
            .command_lists
            .iter()
            .filter(|(id, list)| list.origin == origin && id.raw() <= target.raw())
            .map(|(id, _)| *id)
            .collect();
        pending.sort_by_key(|id| id.raw());
        for list_id in pending {
            if self.command_lists.contains_key(&list_id) {
                continue;
            }
            let definition = &capture.command_lists[&list_id];
            let context = self.deferred_context(origin)?;
            self.execute_commands(capture, &context, &definition.commands, None, None, None)?;
            let raw = Interface::as_raw(&context);
            let vtable = unsafe { &**(raw as *const *const ID3D11DeviceContext_Vtbl) };
            let mut output = std::ptr::null_mut();
            let result = unsafe {
                (vtable.FinishCommandList)(raw, BOOL::from(definition.restore_state), &mut output)
            };
            if result.0 < 0 || output.is_null() {
                return Err(windows_error(format!(
                    "Direct3D 11 FinishCommandList for command list {} failed with 0x{:08x}",
                    list_id.raw(),
                    result.0
                )));
            }
            let command_list = unsafe { ID3D11CommandList::from_raw(output) };
            self.command_lists.insert(list_id, command_list);
        }
        self.command_lists.get(&target).cloned().ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 command list {} was not materialized",
                target.raw()
            ))
        })
    }

    fn track_bound_state(&mut self, capture: &Capture, command: &md::Command) -> Result<(), Error> {
        update_bound_state(capture, command, &mut self.bound, 0)
    }

    fn store_variant_state(&mut self, handle: StateHandle) -> *mut c_void {
        let raw = match &handle {
            StateHandle::Rasterizer(state) => Interface::as_raw(state),
            StateHandle::DepthStencil(state) => Interface::as_raw(state),
            StateHandle::Blend(state) => Interface::as_raw(state),
            StateHandle::Sampler(state) => Interface::as_raw(state),
        };
        self.variant_states.push(handle);
        raw
    }

    fn apply_variant(
        &mut self,
        capture: &Capture,
        context: &ID3D11DeviceContext,
        kind: ReplayVariantKind,
    ) -> Result<Option<AppliedVariant>, Error> {
        let context_raw = Interface::as_raw(context);
        let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
        match kind {
            ReplayVariantKind::DepthTestDisabled | ReplayVariantKind::StencilTestDisabled => {
                let (mut desc, original) = match self.bound.depth_stencil {
                    Some(id) => match capture.states.get(&id) {
                        Some(md::StateObject::DepthStencil(desc)) => {
                            (*desc, self.depth_stencil_state_raw(id)?)
                        }
                        _ => (default_depth_stencil_desc(), std::ptr::null_mut()),
                    },
                    None => (default_depth_stencil_desc(), std::ptr::null_mut()),
                };
                if kind == ReplayVariantKind::DepthTestDisabled {
                    desc.depth_enable = false;
                } else {
                    desc.stencil_enable = false;
                }
                let handle =
                    create_state_handle(&self.device, &md::StateObject::DepthStencil(desc))
                        .map_err(|message| {
                            windows_error(format!(
                                "Direct3D 11 history state variant failed: {message}"
                            ))
                        })?;
                let raw = self.store_variant_state(handle);
                let stencil_ref = self.bound.stencil_ref;
                unsafe { (vtable.OMSetDepthStencilState)(context_raw, raw, stencil_ref) };
                Ok(Some(AppliedVariant::DepthStencil {
                    original,
                    stencil_ref,
                }))
            }
            ReplayVariantKind::CullingDisabled => {
                let (mut desc, original) = match self.bound.rasterizer {
                    Some(id) => match capture.states.get(&id) {
                        Some(md::StateObject::Rasterizer(desc)) => {
                            (*desc, self.rasterizer_raw(id)?)
                        }
                        _ => (default_rasterizer_desc(), std::ptr::null_mut()),
                    },
                    None => (default_rasterizer_desc(), std::ptr::null_mut()),
                };
                desc.cull_mode = 1;
                let handle = create_state_handle(&self.device, &md::StateObject::Rasterizer(desc))
                    .map_err(|message| {
                        windows_error(format!(
                            "Direct3D 11 history state variant failed: {message}"
                        ))
                    })?;
                let raw = self.store_variant_state(handle);
                unsafe { (vtable.RSSetState)(context_raw, raw) };
                Ok(Some(AppliedVariant::Rasterizer { original }))
            }
            ReplayVariantKind::WriteMaskDisabled { slot }
            | ReplayVariantKind::BlendDisabled { slot } => {
                let (mut desc, original) = match self.bound.blend {
                    Some(id) => match capture.states.get(&id) {
                        Some(md::StateObject::Blend(desc)) => (**desc, self.blend_raw(id)?),
                        _ => (default_blend_desc(), std::ptr::null_mut()),
                    },
                    None => (default_blend_desc(), std::ptr::null_mut()),
                };
                let index = if desc.independent_blend_enable {
                    slot as usize
                } else {
                    0
                };
                let Some(target) = desc.render_targets.get_mut(index) else {
                    return Ok(None);
                };
                match kind {
                    ReplayVariantKind::WriteMaskDisabled { .. } => {
                        target.render_target_write_mask = 0xf;
                    }
                    ReplayVariantKind::BlendDisabled { .. } => {
                        target.blend_enable = false;
                    }
                    _ => {}
                }
                let handle =
                    create_state_handle(&self.device, &md::StateObject::Blend(Box::new(desc)))
                        .map_err(|message| {
                            windows_error(format!(
                                "Direct3D 11 history state variant failed: {message}"
                            ))
                        })?;
                let raw = self.store_variant_state(handle);
                let factor = self.bound.blend_factor;
                let sample_mask = self.bound.sample_mask;
                unsafe { (vtable.OMSetBlendState)(context_raw, raw, factor.as_ptr(), sample_mask) };
                Ok(Some(AppliedVariant::Blend {
                    original,
                    factor,
                    sample_mask,
                }))
            }
        }
    }

    fn restore_variant(
        context: &ID3D11DeviceContext,
        applied: AppliedVariant,
    ) -> Result<(), Error> {
        let context_raw = Interface::as_raw(context);
        let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
        match applied {
            AppliedVariant::DepthStencil {
                original,
                stencil_ref,
            } => unsafe {
                (vtable.OMSetDepthStencilState)(context_raw, original, stencil_ref);
            },
            AppliedVariant::Rasterizer { original } => unsafe {
                (vtable.RSSetState)(context_raw, original);
            },
            AppliedVariant::Blend {
                original,
                factor,
                sample_mask,
            } => unsafe {
                (vtable.OMSetBlendState)(context_raw, original, factor.as_ptr(), sample_mask);
            },
        }
        Ok(())
    }

    pub(super) fn execute_commands(
        &mut self,
        capture: &Capture,
        context: &ID3D11DeviceContext,
        commands: &[md::Command],
        edits: Option<&EventEditMap<'_>>,
        limit: Option<usize>,
        variant: Option<ReplayVariant>,
    ) -> Result<(), Error> {
        let context_raw = Interface::as_raw(context);
        let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
        let count = limit.unwrap_or(commands.len()).min(commands.len());
        for (index, command) in commands.iter().take(count).enumerate() {
            if let Some(edits) = edits
                && let Some(resources) = edits.get(&(index as u32 + 1))
            {
                for (resource, data) in resources {
                    let desc = self.descriptor(*resource)?.clone();
                    let raw = self.resource_raw(*resource)?;
                    unsafe { content::write_contents(&self.device, context, raw, &desc, data) }
                        .map_err(|message| {
                            windows_error(format!(
                                "Direct3D 11 event edit for resource {} failed: {message}",
                                resource.raw()
                            ))
                        })?;
                }
            }
            let event = index as u32 + 1;
            let is_main_context = context_raw == Interface::as_raw(&self.context);
            if is_main_context
                && let Some(trace) = self.trace.as_ref()
                && index + 1 == trace.event
            {
                let uav_raw = Interface::as_raw(&trace.uav);
                match trace.stage {
                    md::ShaderStage::Compute => unsafe {
                        (vtable.CSSetUnorderedAccessViews)(
                            context_raw,
                            trace.slot,
                            1,
                            &uav_raw,
                            std::ptr::null(),
                        );
                    },
                    md::ShaderStage::Vertex
                    | md::ShaderStage::Geometry
                    | md::ShaderStage::Hull
                    | md::ShaderStage::Domain
                    | md::ShaderStage::Pixel => unsafe {
                        (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                            context_raw,
                            D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL,
                            std::ptr::null(),
                            std::ptr::null_mut(),
                            trace.slot,
                            1,
                            &uav_raw,
                            std::ptr::null(),
                        );
                    },
                }
            }
            let active_variant = variant.filter(|target| target.event == event);
            let applied = match active_variant {
                Some(target) if is_main_context && is_draw_command(command) => {
                    self.apply_variant(capture, context, target.kind)?
                }
                _ => None,
            };
            match command {
                md::Command::SetInputLayout(layout) => {
                    let raw = match layout {
                        Some(id) => self.input_layout_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    unsafe { (vtable.IASetInputLayout)(context_raw, raw) };
                }
                md::Command::SetVertexBuffers { start_slot, slots } => {
                    let mut buffers = Vec::with_capacity(slots.len());
                    let mut strides = Vec::with_capacity(slots.len());
                    let mut offsets = Vec::with_capacity(slots.len());
                    for slot in slots {
                        match slot {
                            Some(slot) => {
                                buffers.push(self.resource_raw(slot.resource)?);
                                strides.push(slot.stride);
                                offsets.push(slot.offset);
                            }
                            None => {
                                buffers.push(std::ptr::null_mut());
                                strides.push(0);
                                offsets.push(0);
                            }
                        }
                    }
                    unsafe {
                        (vtable.IASetVertexBuffers)(
                            context_raw,
                            *start_slot,
                            slots.len() as u32,
                            if slots.is_empty() {
                                std::ptr::null()
                            } else {
                                buffers.as_ptr()
                            },
                            if slots.is_empty() {
                                std::ptr::null()
                            } else {
                                strides.as_ptr()
                            },
                            if slots.is_empty() {
                                std::ptr::null()
                            } else {
                                offsets.as_ptr()
                            },
                        );
                    }
                }
                md::Command::SetIndexBuffer {
                    resource,
                    format,
                    offset,
                } => {
                    let raw = match resource {
                        Some(id) => self.resource_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    unsafe {
                        (vtable.IASetIndexBuffer)(
                            context_raw,
                            raw,
                            DXGI_FORMAT(*format as i32),
                            *offset,
                        );
                    }
                }
                md::Command::SetPrimitiveTopology(topology) => unsafe {
                    (vtable.IASetPrimitiveTopology)(
                        context_raw,
                        D3D_PRIMITIVE_TOPOLOGY(*topology as i32),
                    );
                },
                md::Command::SetShader {
                    stage,
                    shader,
                    class_instances,
                } => {
                    let raw = match shader {
                        Some(id) => {
                            if let Some(trace) = self.trace.as_ref()
                                && *stage == trace.stage
                                && *id == trace.shader
                            {
                                if !class_instances.is_empty() {
                                    return Err(windows_error(
                                        "Direct3D 11 shader trace cannot substitute a class-linked shader",
                                    ));
                                }
                                trace.alternate
                            } else {
                                self.shader_raw(*id, *stage)?
                            }
                        }
                        None => std::ptr::null_mut(),
                    };
                    let mut instance_pointers = Vec::with_capacity(class_instances.len());
                    for instance in class_instances {
                        instance_pointers.push(match instance {
                            Some(id) => self.class_instance_raw(*id)?,
                            None => std::ptr::null_mut(),
                        });
                    }
                    let instances = if instance_pointers.is_empty() {
                        std::ptr::null()
                    } else {
                        instance_pointers.as_ptr()
                    };
                    let count = instance_pointers.len() as u32;
                    unsafe {
                        match stage {
                            md::ShaderStage::Vertex => {
                                (vtable.VSSetShader)(context_raw, raw, instances, count)
                            }
                            md::ShaderStage::Pixel => {
                                (vtable.PSSetShader)(context_raw, raw, instances, count)
                            }
                            md::ShaderStage::Compute => {
                                (vtable.CSSetShader)(context_raw, raw, instances, count)
                            }
                            md::ShaderStage::Geometry => {
                                (vtable.GSSetShader)(context_raw, raw, instances, count)
                            }
                            md::ShaderStage::Hull => {
                                (vtable.HSSetShader)(context_raw, raw, instances, count)
                            }
                            md::ShaderStage::Domain => {
                                (vtable.DSSetShader)(context_raw, raw, instances, count)
                            }
                        }
                    }
                }
                md::Command::SetConstantBuffers {
                    stage,
                    start_slot,
                    buffers,
                } => {
                    let mut pointers = Vec::with_capacity(buffers.len());
                    for buffer in buffers {
                        pointers.push(match buffer {
                            Some(id) => self.resource_raw(*id)?,
                            None => std::ptr::null_mut(),
                        });
                    }
                    unsafe {
                        match stage {
                            md::ShaderStage::Vertex => (vtable.VSSetConstantBuffers)(
                                context_raw,
                                *start_slot,
                                buffers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Pixel => (vtable.PSSetConstantBuffers)(
                                context_raw,
                                *start_slot,
                                buffers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Compute => (vtable.CSSetConstantBuffers)(
                                context_raw,
                                *start_slot,
                                buffers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Geometry => (vtable.GSSetConstantBuffers)(
                                context_raw,
                                *start_slot,
                                buffers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Hull => (vtable.HSSetConstantBuffers)(
                                context_raw,
                                *start_slot,
                                buffers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Domain => (vtable.DSSetConstantBuffers)(
                                context_raw,
                                *start_slot,
                                buffers.len() as u32,
                                pointers.as_ptr(),
                            ),
                        }
                    }
                }
                md::Command::SetShaderResources {
                    stage,
                    start_slot,
                    views,
                } => {
                    let mut pointers = Vec::with_capacity(views.len());
                    for view in views {
                        pointers.push(match view {
                            Some(id) => self.srv_raw(*id)?,
                            None => std::ptr::null_mut(),
                        });
                    }
                    unsafe {
                        match stage {
                            md::ShaderStage::Vertex => (vtable.VSSetShaderResources)(
                                context_raw,
                                *start_slot,
                                views.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Pixel => (vtable.PSSetShaderResources)(
                                context_raw,
                                *start_slot,
                                views.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Compute => (vtable.CSSetShaderResources)(
                                context_raw,
                                *start_slot,
                                views.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Geometry => (vtable.GSSetShaderResources)(
                                context_raw,
                                *start_slot,
                                views.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Hull => (vtable.HSSetShaderResources)(
                                context_raw,
                                *start_slot,
                                views.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Domain => (vtable.DSSetShaderResources)(
                                context_raw,
                                *start_slot,
                                views.len() as u32,
                                pointers.as_ptr(),
                            ),
                        }
                    }
                }
                md::Command::SetSamplers {
                    stage,
                    start_slot,
                    samplers,
                } => {
                    let mut pointers = Vec::with_capacity(samplers.len());
                    for sampler in samplers {
                        pointers.push(match sampler {
                            Some(id) => self.sampler_raw(*id)?,
                            None => std::ptr::null_mut(),
                        });
                    }
                    unsafe {
                        match stage {
                            md::ShaderStage::Vertex => (vtable.VSSetSamplers)(
                                context_raw,
                                *start_slot,
                                samplers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Pixel => (vtable.PSSetSamplers)(
                                context_raw,
                                *start_slot,
                                samplers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Compute => (vtable.CSSetSamplers)(
                                context_raw,
                                *start_slot,
                                samplers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Geometry => (vtable.GSSetSamplers)(
                                context_raw,
                                *start_slot,
                                samplers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Hull => (vtable.HSSetSamplers)(
                                context_raw,
                                *start_slot,
                                samplers.len() as u32,
                                pointers.as_ptr(),
                            ),
                            md::ShaderStage::Domain => (vtable.DSSetSamplers)(
                                context_raw,
                                *start_slot,
                                samplers.len() as u32,
                                pointers.as_ptr(),
                            ),
                        }
                    }
                }
                md::Command::SetUnorderedAccessViews {
                    start_slot,
                    views,
                    initial_counts,
                } => {
                    let mut pointers = Vec::with_capacity(views.len());
                    for view in views {
                        pointers.push(match view {
                            Some(id) => self.uav_raw(*id)?,
                            None => std::ptr::null_mut(),
                        });
                    }
                    unsafe {
                        (vtable.CSSetUnorderedAccessViews)(
                            context_raw,
                            *start_slot,
                            views.len() as u32,
                            if views.is_empty() {
                                std::ptr::null()
                            } else {
                                pointers.as_ptr()
                            },
                            if initial_counts.is_empty() {
                                std::ptr::null()
                            } else {
                                initial_counts.as_ptr()
                            },
                        );
                    }
                }
                md::Command::SetRenderTargets {
                    render_targets,
                    depth_stencil,
                } => {
                    let mut pointers = Vec::with_capacity(render_targets.len());
                    for view in render_targets {
                        pointers.push(match view {
                            Some(id) => self.rtv_raw(*id)?,
                            None => std::ptr::null_mut(),
                        });
                    }
                    let depth = match depth_stencil {
                        Some(id) => self.dsv_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    unsafe {
                        (vtable.OMSetRenderTargets)(
                            context_raw,
                            render_targets.len() as u32,
                            if render_targets.is_empty() {
                                std::ptr::null()
                            } else {
                                pointers.as_ptr()
                            },
                            depth,
                        );
                    }
                }
                md::Command::SetRenderTargetsAndUnorderedAccessViews {
                    render_targets,
                    depth_stencil,
                    uav_start_slot,
                    uavs,
                    initial_counts,
                } => {
                    let (rtv_count, rtv_pointers, depth) = match render_targets {
                        Some(render_targets) => {
                            let mut pointers = Vec::with_capacity(render_targets.len());
                            for view in render_targets {
                                pointers.push(match view {
                                    Some(id) => self.rtv_raw(*id)?,
                                    None => std::ptr::null_mut(),
                                });
                            }
                            let depth = match depth_stencil {
                                Some(id) => self.dsv_raw(*id)?,
                                None => std::ptr::null_mut(),
                            };
                            (render_targets.len() as u32, pointers, depth)
                        }
                        None => (
                            D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL,
                            Vec::new(),
                            std::ptr::null_mut(),
                        ),
                    };
                    let (uav_count, uav_pointers, counts) = match uavs {
                        Some(uavs) => {
                            let mut pointers = Vec::with_capacity(uavs.len());
                            for view in uavs {
                                pointers.push(match view {
                                    Some(id) => self.uav_raw(*id)?,
                                    None => std::ptr::null_mut(),
                                });
                            }
                            let counts = if initial_counts.is_empty() {
                                Vec::new()
                            } else {
                                initial_counts.clone()
                            };
                            (uavs.len() as u32, pointers, counts)
                        }
                        None => (D3D11_KEEP_UNORDERED_ACCESS_VIEWS, Vec::new(), Vec::new()),
                    };
                    unsafe {
                        (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                            context_raw,
                            rtv_count,
                            if render_targets.is_some() && !rtv_pointers.is_empty() {
                                rtv_pointers.as_ptr()
                            } else {
                                std::ptr::null()
                            },
                            depth,
                            *uav_start_slot,
                            uav_count,
                            if uavs.is_some() && !uav_pointers.is_empty() {
                                uav_pointers.as_ptr()
                            } else {
                                std::ptr::null()
                            },
                            if counts.is_empty() {
                                std::ptr::null()
                            } else {
                                counts.as_ptr()
                            },
                        );
                    }
                }
                md::Command::SetBlendState {
                    state,
                    factor,
                    sample_mask,
                } => {
                    let raw = match state {
                        Some(id) => self.blend_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    unsafe {
                        (vtable.OMSetBlendState)(context_raw, raw, factor.as_ptr(), *sample_mask);
                    }
                }
                md::Command::SetDepthStencilState { state, stencil_ref } => {
                    let raw = match state {
                        Some(id) => self.depth_stencil_state_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    unsafe {
                        (vtable.OMSetDepthStencilState)(context_raw, raw, *stencil_ref);
                    }
                }
                md::Command::SetRasterizerState(state) => {
                    let raw = match state {
                        Some(id) => self.rasterizer_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    unsafe { (vtable.RSSetState)(context_raw, raw) };
                }
                md::Command::SetViewports(viewports) => {
                    let converted: Vec<D3D11_VIEWPORT> = viewports
                        .iter()
                        .map(|viewport| D3D11_VIEWPORT {
                            TopLeftX: viewport.top_left_x,
                            TopLeftY: viewport.top_left_y,
                            Width: viewport.width,
                            Height: viewport.height,
                            MinDepth: viewport.min_depth,
                            MaxDepth: viewport.max_depth,
                        })
                        .collect();
                    unsafe {
                        (vtable.RSSetViewports)(
                            context_raw,
                            converted.len() as u32,
                            if converted.is_empty() {
                                std::ptr::null()
                            } else {
                                converted.as_ptr()
                            },
                        );
                    }
                }
                md::Command::SetScissorRects(rects) => {
                    let converted: Vec<RECT> = rects
                        .iter()
                        .map(|rect| RECT {
                            left: rect.left,
                            top: rect.top,
                            right: rect.right,
                            bottom: rect.bottom,
                        })
                        .collect();
                    unsafe {
                        (vtable.RSSetScissorRects)(
                            context_raw,
                            converted.len() as u32,
                            if converted.is_empty() {
                                std::ptr::null()
                            } else {
                                converted.as_ptr()
                            },
                        );
                    }
                }
                md::Command::ClearRenderTargetView { view, color } => {
                    let raw = self.rtv_raw(*view)?;
                    unsafe {
                        (vtable.ClearRenderTargetView)(context_raw, raw, color.as_ptr());
                    }
                }
                md::Command::ClearDepthStencilView {
                    view,
                    flags,
                    depth,
                    stencil,
                } => {
                    let raw = self.dsv_raw(*view)?;
                    unsafe {
                        (vtable.ClearDepthStencilView)(context_raw, raw, *flags, *depth, *stencil);
                    }
                }
                md::Command::ClearUnorderedAccessViewUint { view, values } => {
                    let raw = self.uav_raw(*view)?;
                    unsafe {
                        (vtable.ClearUnorderedAccessViewUint)(context_raw, raw, values.as_ptr());
                    }
                }
                md::Command::ClearUnorderedAccessViewFloat { view, values } => {
                    let raw = self.uav_raw(*view)?;
                    unsafe {
                        (vtable.ClearUnorderedAccessViewFloat)(context_raw, raw, values.as_ptr());
                    }
                }
                md::Command::Draw {
                    vertex_count,
                    start_vertex,
                } => unsafe {
                    (vtable.Draw)(context_raw, *vertex_count, *start_vertex);
                },
                md::Command::DrawIndexed {
                    index_count,
                    start_index,
                    base_vertex,
                } => unsafe {
                    (vtable.DrawIndexed)(context_raw, *index_count, *start_index, *base_vertex);
                },
                md::Command::DrawInstanced {
                    vertex_count_per_instance,
                    instance_count,
                    start_vertex,
                    start_instance,
                } => unsafe {
                    (vtable.DrawInstanced)(
                        context_raw,
                        *vertex_count_per_instance,
                        *instance_count,
                        *start_vertex,
                        *start_instance,
                    );
                },
                md::Command::DrawIndexedInstanced {
                    index_count_per_instance,
                    instance_count,
                    start_index,
                    base_vertex,
                    start_instance,
                } => unsafe {
                    (vtable.DrawIndexedInstanced)(
                        context_raw,
                        *index_count_per_instance,
                        *instance_count,
                        *start_index,
                        *base_vertex,
                        *start_instance,
                    );
                },
                md::Command::Dispatch { x, y, z } => unsafe {
                    (vtable.Dispatch)(context_raw, *x, *y, *z);
                },
                md::Command::CopyResource {
                    destination,
                    source,
                } => {
                    let destination = self.resource_raw(*destination)?;
                    let source = self.resource_raw(*source)?;
                    unsafe { (vtable.CopyResource)(context_raw, destination, source) };
                }
                md::Command::CopySubresourceRegion {
                    destination,
                    destination_subresource,
                    destination_x,
                    destination_y,
                    destination_z,
                    source,
                    source_subresource,
                    source_box,
                } => {
                    let destination_raw = self.resource_raw(*destination)?;
                    let source_raw = self.resource_raw(*source)?;
                    let box_value = source_box.as_ref().map(content::copy_box);
                    unsafe {
                        (vtable.CopySubresourceRegion)(
                            context_raw,
                            destination_raw,
                            *destination_subresource,
                            *destination_x,
                            *destination_y,
                            *destination_z,
                            source_raw,
                            *source_subresource,
                            box_value
                                .as_ref()
                                .map_or(std::ptr::null(), |rect| rect as *const _),
                        );
                    }
                }
                md::Command::UpdateSubresource {
                    destination,
                    destination_subresource,
                    destination_box,
                    data,
                } => {
                    let desc = self.descriptor(*destination)?;
                    let raw = self.resource_raw(*destination)?;
                    unsafe {
                        content::apply_update(
                            context,
                            raw,
                            desc,
                            *destination_subresource,
                            destination_box.as_ref(),
                            data,
                        )
                    }
                    .map_err(windows_error)?;
                }
                md::Command::MapWrite {
                    resource,
                    subresource,
                    map_type,
                    data,
                } => {
                    let desc = self.descriptor(*resource)?;
                    let raw = self.resource_raw(*resource)?;
                    unsafe {
                        content::apply_map_write(context, raw, desc, *subresource, *map_type, data)
                    }
                    .map_err(windows_error)?;
                }
                md::Command::ResolveSubresource {
                    destination,
                    destination_subresource,
                    source,
                    source_subresource,
                    format,
                } => {
                    let destination = self.resource_raw(*destination)?;
                    let source = self.resource_raw(*source)?;
                    unsafe {
                        (vtable.ResolveSubresource)(
                            context_raw,
                            destination,
                            *destination_subresource,
                            source,
                            *source_subresource,
                            DXGI_FORMAT(*format as i32),
                        );
                    }
                }
                md::Command::GenerateMips(view) => {
                    let raw = self.srv_raw(*view)?;
                    unsafe { (vtable.GenerateMips)(context_raw, raw) };
                }
                md::Command::SetConstantBufferRanges {
                    stage,
                    start_slot,
                    buffers,
                    first_constants,
                    num_constants,
                } => {
                    let mut pointers = Vec::with_capacity(buffers.len());
                    for buffer in buffers {
                        pointers.push(match buffer {
                            Some(id) => self.resource_raw(*id)?,
                            None => std::ptr::null_mut(),
                        });
                    }
                    let context1 = context.cast::<ID3D11DeviceContext1>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 constant buffer ranges require ID3D11DeviceContext1: {error}"
                        ))
                    })?;
                    let raw1 = Interface::as_raw(&context1);
                    let vtable1 = unsafe { &**(raw1 as *const *const ID3D11DeviceContext1_Vtbl) };
                    let count = buffers.len() as u32;
                    let first = if first_constants.is_empty() {
                        std::ptr::null()
                    } else {
                        first_constants.as_ptr()
                    };
                    let num = if num_constants.is_empty() {
                        std::ptr::null()
                    } else {
                        num_constants.as_ptr()
                    };
                    unsafe {
                        match stage {
                            md::ShaderStage::Vertex => (vtable1.VSSetConstantBuffers1)(
                                raw1,
                                *start_slot,
                                count,
                                pointers.as_ptr(),
                                first,
                                num,
                            ),
                            md::ShaderStage::Pixel => (vtable1.PSSetConstantBuffers1)(
                                raw1,
                                *start_slot,
                                count,
                                pointers.as_ptr(),
                                first,
                                num,
                            ),
                            md::ShaderStage::Compute => (vtable1.CSSetConstantBuffers1)(
                                raw1,
                                *start_slot,
                                count,
                                pointers.as_ptr(),
                                first,
                                num,
                            ),
                            md::ShaderStage::Geometry => (vtable1.GSSetConstantBuffers1)(
                                raw1,
                                *start_slot,
                                count,
                                pointers.as_ptr(),
                                first,
                                num,
                            ),
                            md::ShaderStage::Hull => (vtable1.HSSetConstantBuffers1)(
                                raw1,
                                *start_slot,
                                count,
                                pointers.as_ptr(),
                                first,
                                num,
                            ),
                            md::ShaderStage::Domain => (vtable1.DSSetConstantBuffers1)(
                                raw1,
                                *start_slot,
                                count,
                                pointers.as_ptr(),
                                first,
                                num,
                            ),
                        }
                    }
                }
                md::Command::SetStreamOutputTargets { targets } => {
                    let mut pointers = Vec::with_capacity(targets.len());
                    let mut offsets = Vec::with_capacity(targets.len());
                    for target in targets {
                        match target {
                            Some(target) => {
                                pointers.push(self.resource_raw(target.buffer)?);
                                offsets.push(target.offset);
                            }
                            None => {
                                pointers.push(std::ptr::null_mut());
                                offsets.push(0);
                            }
                        }
                    }
                    unsafe {
                        (vtable.SOSetTargets)(
                            context_raw,
                            targets.len() as u32,
                            if pointers.is_empty() {
                                std::ptr::null()
                            } else {
                                pointers.as_ptr()
                            },
                            if offsets.is_empty() {
                                std::ptr::null()
                            } else {
                                offsets.as_ptr()
                            },
                        );
                    }
                }
                md::Command::DrawAuto => unsafe { (vtable.DrawAuto)(context_raw) },
                md::Command::DrawInstancedIndirect { buffer, offset } => {
                    let buffer = self.resource_raw(*buffer)?;
                    unsafe { (vtable.DrawInstancedIndirect)(context_raw, buffer, *offset) };
                }
                md::Command::DrawIndexedInstancedIndirect { buffer, offset } => {
                    let buffer = self.resource_raw(*buffer)?;
                    unsafe { (vtable.DrawIndexedInstancedIndirect)(context_raw, buffer, *offset) };
                }
                md::Command::DispatchIndirect { buffer, offset } => {
                    let buffer = self.resource_raw(*buffer)?;
                    unsafe { (vtable.DispatchIndirect)(context_raw, buffer, *offset) };
                }
                md::Command::BeginQuery(query) => {
                    let query = self.query_raw(*query)?;
                    unsafe { (vtable.Begin)(context_raw, query) };
                }
                md::Command::EndQuery(query) => {
                    let query = self.query_raw(*query)?;
                    unsafe { (vtable.End)(context_raw, query) };
                }
                md::Command::SetPredication { predicate, value } => {
                    let raw = match predicate {
                        Some(id) => self.predicate_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    unsafe { (vtable.SetPredication)(context_raw, raw, BOOL::from(*value)) };
                }
                md::Command::CopyStructureCount {
                    destination,
                    destination_offset,
                    source,
                } => {
                    let destination = self.resource_raw(*destination)?;
                    let source = self.uav_raw(*source)?;
                    unsafe {
                        (vtable.CopyStructureCount)(
                            context_raw,
                            destination,
                            *destination_offset,
                            source,
                        );
                    }
                }
                md::Command::CopySubresourceRegion1 {
                    destination,
                    destination_subresource,
                    destination_x,
                    destination_y,
                    destination_z,
                    source,
                    source_subresource,
                    source_box,
                    copy_flags: _,
                } => {
                    let destination_raw = self.resource_raw(*destination)?;
                    let source_raw = self.resource_raw(*source)?;
                    let box_value = source_box.as_ref().map(content::copy_box);
                    unsafe {
                        (vtable.CopySubresourceRegion)(
                            context_raw,
                            destination_raw,
                            *destination_subresource,
                            *destination_x,
                            *destination_y,
                            *destination_z,
                            source_raw,
                            *source_subresource,
                            box_value
                                .as_ref()
                                .map_or(std::ptr::null(), |rect| rect as *const _),
                        );
                    }
                }
                md::Command::UpdateSubresource1 {
                    destination,
                    destination_subresource,
                    destination_box,
                    data,
                    copy_flags: _,
                } => {
                    let desc = self.descriptor(*destination)?;
                    let raw = self.resource_raw(*destination)?;
                    unsafe {
                        content::apply_update(
                            context,
                            raw,
                            desc,
                            *destination_subresource,
                            destination_box.as_ref(),
                            data,
                        )
                    }
                    .map_err(windows_error)?;
                }
                md::Command::ClearView { view, color, rects } => {
                    let raw_view = self.view_raw(*view)?;
                    let context1 = context.cast::<ID3D11DeviceContext1>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 ClearView requires ID3D11DeviceContext1: {error}"
                        ))
                    })?;
                    let raw1 = Interface::as_raw(&context1);
                    let vtable1 = unsafe { &**(raw1 as *const *const ID3D11DeviceContext1_Vtbl) };
                    let converted: Vec<RECT> = rects
                        .iter()
                        .map(|rect| RECT {
                            left: rect.left,
                            top: rect.top,
                            right: rect.right,
                            bottom: rect.bottom,
                        })
                        .collect();
                    unsafe {
                        (vtable1.ClearView)(
                            raw1,
                            raw_view,
                            color.as_ptr(),
                            if converted.is_empty() {
                                std::ptr::null()
                            } else {
                                converted.as_ptr()
                            },
                            converted.len() as u32,
                        );
                    }
                }
                md::Command::DiscardResource(resource) => {
                    let raw = self.resource_raw(*resource)?;
                    let context1 = context.cast::<ID3D11DeviceContext1>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 DiscardResource requires ID3D11DeviceContext1: {error}"
                        ))
                    })?;
                    let raw1 = Interface::as_raw(&context1);
                    let vtable1 = unsafe { &**(raw1 as *const *const ID3D11DeviceContext1_Vtbl) };
                    unsafe { (vtable1.DiscardResource)(raw1, raw) };
                }
                md::Command::DiscardView { view, rects } => {
                    let raw_view = self.view_raw(*view)?;
                    let context1 = context.cast::<ID3D11DeviceContext1>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 DiscardView requires ID3D11DeviceContext1: {error}"
                        ))
                    })?;
                    let raw1 = Interface::as_raw(&context1);
                    let vtable1 = unsafe { &**(raw1 as *const *const ID3D11DeviceContext1_Vtbl) };
                    if rects.is_empty() {
                        unsafe { (vtable1.DiscardView)(raw1, raw_view) };
                    } else {
                        let converted: Vec<RECT> = rects
                            .iter()
                            .map(|rect| RECT {
                                left: rect.left,
                                top: rect.top,
                                right: rect.right,
                                bottom: rect.bottom,
                            })
                            .collect();
                        unsafe {
                            (vtable1.DiscardView1)(
                                raw1,
                                raw_view,
                                converted.as_ptr(),
                                converted.len() as u32,
                            );
                        }
                    }
                }
                md::Command::SetResourceMinLOD { resource, min_lod } => {
                    let raw = self.resource_raw(*resource)?;
                    unsafe { (vtable.SetResourceMinLOD)(context_raw, raw, *min_lod) };
                }
                md::Command::ExecuteCommandList {
                    list,
                    restore_state,
                } => {
                    let command_list = self.materialize_command_list(capture, *list)?;
                    unsafe {
                        (vtable.ExecuteCommandList)(
                            context_raw,
                            Interface::as_raw(&command_list),
                            BOOL::from(*restore_state),
                        );
                    }
                }
                md::Command::ClearState => unsafe { (vtable.ClearState)(context_raw) },
                md::Command::Flush => unsafe { (vtable.Flush)(context_raw) },
                md::Command::SwapDeviceContextState { state } => {
                    let state_raw = self.context_state_raw(*state)?;
                    let context1 = context.cast::<ID3D11DeviceContext1>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 SwapDeviceContextState requires ID3D11DeviceContext1: {error}"
                        ))
                    })?;
                    let raw1 = Interface::as_raw(&context1);
                    let vtable1 = unsafe { &**(raw1 as *const *const ID3D11DeviceContext1_Vtbl) };
                    let mut previous: *mut c_void = std::ptr::null_mut();
                    unsafe {
                        (vtable1.SwapDeviceContextState)(raw1, state_raw, &mut previous);
                    }
                    if !previous.is_null() {
                        unsafe { release_interface(previous) };
                    }
                }
                md::Command::SignalFence { fence, value } => {
                    let fence_raw = self.fence_raw(*fence)?;
                    let context4 = context.cast::<ID3D11DeviceContext4>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 fence signal requires ID3D11DeviceContext4: {error}"
                        ))
                    })?;
                    let raw4 = Interface::as_raw(&context4);
                    let vtable4 = unsafe { &**(raw4 as *const *const ID3D11DeviceContext4_Vtbl) };
                    let result = unsafe { (vtable4.Signal)(raw4, fence_raw, *value) };
                    if result.0 < 0 {
                        return Err(windows_error(format!(
                            "Direct3D 11 fence signal failed with 0x{:08x}",
                            result.0
                        )));
                    }
                }
                md::Command::WaitFence { fence, value } => {
                    let fence_raw = self.fence_raw(*fence)?;
                    let context4 = context.cast::<ID3D11DeviceContext4>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 fence wait requires ID3D11DeviceContext4: {error}"
                        ))
                    })?;
                    let raw4 = Interface::as_raw(&context4);
                    let vtable4 = unsafe { &**(raw4 as *const *const ID3D11DeviceContext4_Vtbl) };
                    let result = unsafe { (vtable4.Wait)(raw4, fence_raw, *value) };
                    if result.0 < 0 {
                        return Err(windows_error(format!(
                            "Direct3D 11 fence wait failed with 0x{:08x}",
                            result.0
                        )));
                    }
                }
                md::Command::Flush1 { context_type } => {
                    let context3 = context.cast::<ID3D11DeviceContext3>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 Flush1 requires ID3D11DeviceContext3: {error}"
                        ))
                    })?;
                    let raw3 = Interface::as_raw(&context3);
                    let vtable3 = unsafe { &**(raw3 as *const *const ID3D11DeviceContext3_Vtbl) };
                    unsafe {
                        (vtable3.Flush1)(
                            raw3,
                            D3D11_CONTEXT_TYPE(*context_type as i32),
                            HANDLE::default(),
                        );
                    }
                }
                md::Command::SetHardwareProtectionState { enabled } => {
                    let context3 = context.cast::<ID3D11DeviceContext3>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 SetHardwareProtectionState requires ID3D11DeviceContext3: {error}"
                        ))
                    })?;
                    let raw3 = Interface::as_raw(&context3);
                    let vtable3 = unsafe { &**(raw3 as *const *const ID3D11DeviceContext3_Vtbl) };
                    unsafe {
                        (vtable3.SetHardwareProtectionState)(raw3, BOOL::from(*enabled));
                    }
                }
                md::Command::UpdateTileMappings { update } => {
                    self.apply_tile_update(update)?;
                }
                md::Command::CopyTileMappings { copy } => {
                    self.apply_tile_copy(copy)?;
                }
                md::Command::CopyTiles {
                    tiled_resource,
                    tile_region_start,
                    tile_region_size,
                    buffer,
                    buffer_start_offset,
                    flags,
                } => {
                    let context2 = context.cast::<ID3D11DeviceContext2>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CopyTiles requires ID3D11DeviceContext2: {error}"
                        ))
                    })?;
                    let raw2 = Interface::as_raw(&context2);
                    let vtable2 = unsafe { &**(raw2 as *const *const ID3D11DeviceContext2_Vtbl) };
                    let resource = self.resource_raw(*tiled_resource)?;
                    let buffer = self.resource_raw(*buffer)?;
                    let start = tile_coordinate_to_windows(tile_region_start);
                    let size = tile_region_to_windows(tile_region_size);
                    unsafe {
                        (vtable2.CopyTiles)(
                            raw2,
                            resource,
                            &start,
                            &size,
                            buffer,
                            *buffer_start_offset,
                            *flags,
                        );
                    }
                }
                md::Command::UpdateTiles {
                    destination,
                    tile_region_start,
                    tile_region_size,
                    data,
                    flags,
                } => {
                    let expected = (tile_region_size.num_tiles as usize)
                        .checked_mul(65536)
                        .ok_or_else(|| {
                            windows_error("Direct3D 11 UpdateTiles data size overflow")
                        })?;
                    if data.len() != expected {
                        return Err(windows_error(format!(
                            "Direct3D 11 UpdateTiles carries {} bytes, expected {expected}",
                            data.len()
                        )));
                    }
                    let context2 = context.cast::<ID3D11DeviceContext2>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 UpdateTiles requires ID3D11DeviceContext2: {error}"
                        ))
                    })?;
                    let raw2 = Interface::as_raw(&context2);
                    let vtable2 = unsafe { &**(raw2 as *const *const ID3D11DeviceContext2_Vtbl) };
                    let resource = self.resource_raw(*destination)?;
                    let start = tile_coordinate_to_windows(tile_region_start);
                    let size = tile_region_to_windows(tile_region_size);
                    unsafe {
                        (vtable2.UpdateTiles)(
                            raw2,
                            resource,
                            &start,
                            &size,
                            data.as_ptr().cast::<c_void>(),
                            *flags,
                        );
                    }
                }
                md::Command::ResizeTilePool {
                    tile_pool,
                    new_size,
                } => {
                    let context2 = context.cast::<ID3D11DeviceContext2>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 ResizeTilePool requires ID3D11DeviceContext2: {error}"
                        ))
                    })?;
                    let raw2 = Interface::as_raw(&context2);
                    let vtable2 = unsafe { &**(raw2 as *const *const ID3D11DeviceContext2_Vtbl) };
                    let pool = self.resource_raw(*tile_pool)?;
                    let result = unsafe { (vtable2.ResizeTilePool)(raw2, pool, *new_size) };
                    if result.0 < 0 {
                        return Err(windows_error(format!(
                            "Direct3D 11 ResizeTilePool failed with 0x{:08x}",
                            result.0
                        )));
                    }
                }
                md::Command::TiledResourceBarrier { before, after } => {
                    let context2 = context.cast::<ID3D11DeviceContext2>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 TiledResourceBarrier requires ID3D11DeviceContext2: {error}"
                        ))
                    })?;
                    let raw2 = Interface::as_raw(&context2);
                    let vtable2 = unsafe { &**(raw2 as *const *const ID3D11DeviceContext2_Vtbl) };
                    let before_raw = match before {
                        Some(id) => self.child_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    let after_raw = match after {
                        Some(id) => self.child_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    unsafe { (vtable2.TiledResourceBarrier)(raw2, before_raw, after_raw) };
                }
                md::Command::SetMarker { label, data } => {
                    let context2 = context.cast::<ID3D11DeviceContext2>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 marker requires ID3D11DeviceContext2: {error}"
                        ))
                    })?;
                    let raw2 = Interface::as_raw(&context2);
                    let vtable2 = unsafe { &**(raw2 as *const *const ID3D11DeviceContext2_Vtbl) };
                    let label = wide_string(label);
                    unsafe {
                        (vtable2.SetMarkerInt)(raw2, PCWSTR(label.as_ptr()), *data);
                    }
                }
                md::Command::BeginEvent { label, data } => {
                    let context2 = context.cast::<ID3D11DeviceContext2>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 event begins require ID3D11DeviceContext2: {error}"
                        ))
                    })?;
                    let raw2 = Interface::as_raw(&context2);
                    let vtable2 = unsafe { &**(raw2 as *const *const ID3D11DeviceContext2_Vtbl) };
                    let label = wide_string(label);
                    unsafe {
                        (vtable2.BeginEventInt)(raw2, PCWSTR(label.as_ptr()), *data);
                    }
                }
                md::Command::EndEvent => {
                    let context2 = context.cast::<ID3D11DeviceContext2>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 event ends require ID3D11DeviceContext2: {error}"
                        ))
                    })?;
                    let raw2 = Interface::as_raw(&context2);
                    let vtable2 = unsafe { &**(raw2 as *const *const ID3D11DeviceContext2_Vtbl) };
                    unsafe { (vtable2.EndEvent)(raw2) };
                }
                md::Command::WriteSubresource {
                    resource,
                    subresource,
                    destination_box,
                    data,
                } => {
                    let desc = self.descriptor(*resource)?;
                    let resource = self.resource_raw(*resource)?;
                    let device3 = self.device.cast::<ID3D11Device3>().map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 WriteToSubresource requires ID3D11Device3: {error}"
                        ))
                    })?;
                    let raw3 = Interface::as_raw(&device3);
                    let vtable3 = unsafe { &**(raw3 as *const *const ID3D11Device3_Vtbl) };
                    match &desc.kind {
                        md::ResourceKind::Buffer(buffer) => {
                            if destination_box.is_some() {
                                return Err(windows_error(
                                    "Direct3D 11 buffer WriteToSubresource cannot carry a box",
                                ));
                            }
                            if data.len() != buffer.byte_width as usize {
                                return Err(windows_error(format!(
                                    "Direct3D 11 WriteToSubresource carries {} bytes, expected {}",
                                    data.len(),
                                    buffer.byte_width
                                )));
                            }
                            unsafe {
                                (vtable3.WriteToSubresource)(
                                    raw3,
                                    resource,
                                    *subresource,
                                    std::ptr::null(),
                                    data.as_ptr().cast::<c_void>(),
                                    0,
                                    0,
                                );
                            }
                        }
                        kind => {
                            if let Some(layout) = planar_layout(kind).map_err(windows_error)? {
                                if destination_box.is_some() {
                                    return Err(windows_error(
                                        "Direct3D 11 planar WriteToSubresource cannot carry a box",
                                    ));
                                }
                                if *subresource >= layout.layers {
                                    return Err(windows_error(format!(
                                        "Direct3D 11 planar subresource {subresource} is out of range"
                                    )));
                                }
                                let pitch = layout.native_pitch().map_err(windows_error)?;
                                let size =
                                    layout.native_layer_size(pitch).map_err(windows_error)?;
                                let mut native = vec![0u8; size];
                                layout
                                    .unpack_layer_subresource(
                                        *subresource,
                                        data,
                                        pitch,
                                        &mut native,
                                    )
                                    .map_err(windows_error)?;
                                let depth_pitch = u32::try_from(size).map_err(|_| {
                                    windows_error(
                                        "Direct3D 11 planar WriteToSubresource depth pitch exceeds u32",
                                    )
                                })?;
                                unsafe {
                                    (vtable3.WriteToSubresource)(
                                        raw3,
                                        resource,
                                        *subresource,
                                        std::ptr::null(),
                                        native.as_ptr().cast::<c_void>(),
                                        pitch,
                                        depth_pitch,
                                    );
                                }
                                continue;
                            }
                            let (rect, extent, row_bytes) = content::box_for_subresource(
                                desc,
                                *subresource,
                                destination_box.as_ref(),
                            )
                            .map_err(windows_error)?;
                            let format = content::format_of(kind).ok_or_else(|| {
                                windows_error(
                                    "Direct3D 11 WriteToSubresource texture has no format",
                                )
                            })?;
                            let rows =
                                content::format_rows(format, extent[1]).map_err(windows_error)?;
                            let expected = row_bytes as usize * rows as usize * extent[2] as usize;
                            if data.len() != expected {
                                return Err(windows_error(format!(
                                    "Direct3D 11 WriteToSubresource carries {} bytes, expected {expected}",
                                    data.len()
                                )));
                            }
                            let depth_pitch = row_bytes.checked_mul(rows).ok_or_else(|| {
                                windows_error("Direct3D 11 WriteToSubresource depth pitch overflow")
                            })?;
                            unsafe {
                                (vtable3.WriteToSubresource)(
                                    raw3,
                                    resource,
                                    *subresource,
                                    &rect,
                                    data.as_ptr().cast::<c_void>(),
                                    row_bytes,
                                    depth_pitch,
                                );
                            }
                        }
                    }
                }
                md::Command::AcquireKeyedMutex { .. } | md::Command::ReleaseKeyedMutex { .. } => {}
            }
            if let Some(applied) = applied {
                Self::restore_variant(context, applied)?;
            }
            if is_main_context {
                self.track_bound_state(capture, command)?;
            }
        }
        Ok(())
    }

    pub(super) fn validation(&self) -> Option<ValidationReport> {
        let queue = self.info_queue.as_ref()?;
        let count = unsafe { queue.GetNumStoredMessages() };
        let mut report = ValidationReport::default();
        for index in 0..count {
            let mut length = 0usize;
            let _ = unsafe { queue.GetMessage(index, None, &mut length) };
            if length == 0 {
                continue;
            }
            let mut buffer = vec![0u64; length.div_ceil(8)];
            let message_pointer = buffer.as_mut_ptr().cast::<D3D11_MESSAGE>();
            if unsafe { queue.GetMessage(index, Some(message_pointer), &mut length) }.is_err() {
                continue;
            }
            let message = unsafe { &*message_pointer };
            let description = if message.pDescription.is_null()
                || message.DescriptionByteLength == 0
            {
                String::new()
            } else {
                let bytes = unsafe {
                    std::slice::from_raw_parts(message.pDescription, message.DescriptionByteLength)
                };
                String::from_utf8_lossy(bytes)
                    .trim_end_matches('\0')
                    .to_owned()
            };
            let severity = message.Severity.0;
            let is_error = severity == D3D11_MESSAGE_SEVERITY_CORRUPTION.0
                || severity == D3D11_MESSAGE_SEVERITY_ERROR.0;
            if is_error {
                report.errors += 1;
            }
            let label = if is_error {
                "error"
            } else if severity == D3D11_MESSAGE_SEVERITY_WARNING.0 {
                "warning"
            } else {
                "info"
            };
            report.messages.push(format!("{label}: {description}"));
        }
        Some(report)
    }
}

#[derive(Clone, Default)]
struct ProbeState {
    gs: Option<ObjectId>,
    so_slot0: Option<ObjectId>,
    filled_vertices: BTreeMap<ObjectId, u64>,
}

#[derive(Default)]
struct ProbeEffects {
    stream_writes: Vec<(ObjectId, u32)>,
    resets: Vec<ObjectId>,
}

fn update_bound_state(
    capture: &Capture,
    command: &md::Command,
    bound: &mut BoundState,
    depth: u32,
) -> Result<(), Error> {
    match command {
        md::Command::SetBlendState {
            state,
            factor,
            sample_mask,
        } => {
            bound.blend = *state;
            bound.blend_factor = *factor;
            bound.sample_mask = *sample_mask;
        }
        md::Command::SetDepthStencilState { state, stencil_ref } => {
            bound.depth_stencil = *state;
            bound.stencil_ref = *stencil_ref;
        }
        md::Command::SetRasterizerState(state) => bound.rasterizer = *state,
        md::Command::ClearState | md::Command::SwapDeviceContextState { .. } => {
            *bound = BoundState::default();
        }
        md::Command::ExecuteCommandList {
            list,
            restore_state: false,
        } => {
            if depth >= 8 {
                return Err(windows_error(
                    "Direct3D 11 command list nesting exceeds 8 levels",
                ));
            }
            let Some(definition) = capture.command_lists.get(list) else {
                return Ok(());
            };
            let mut inner = bound.clone();
            for command in &definition.commands {
                update_bound_state(capture, command, &mut inner, depth + 1)?;
            }
            *bound = inner;
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn is_draw_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Draw { .. }
            | md::Command::DrawIndexed { .. }
            | md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DrawAuto
            | md::Command::DrawInstancedIndirect { .. }
            | md::Command::DrawIndexedInstancedIndirect { .. }
    )
}

fn stream_output_vertices_per_primitive(
    capture: &Capture,
    gs: Option<ObjectId>,
) -> Result<Option<u32>, Error> {
    let Some(gs) = gs else {
        return Ok(None);
    };
    let Some(shader) = capture.shaders.get(&gs) else {
        return Ok(None);
    };
    if shader.stream_output.is_none() {
        return Ok(None);
    }
    let vertices = lampas_shader::dxbc::geometry_output_vertices_per_primitive(&shader.bytecode)
        .ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 geometry shader {} stream output topology cannot be decoded",
                gs.raw()
            ))
        })?;
    Ok(Some(vertices))
}

fn apply_probe_state(
    state: &mut ProbeState,
    effects: &mut ProbeEffects,
    capture: &Capture,
    command: &md::Command,
    depth: u32,
) -> Result<(), Error> {
    match command {
        md::Command::SetShader {
            stage: md::ShaderStage::Geometry,
            shader,
            class_instances,
        } => {
            state.gs = if class_instances.is_empty() {
                *shader
            } else {
                class_instances.iter().flatten().next().copied()
            };
        }
        md::Command::SetShader { stage, .. } if *stage != md::ShaderStage::Geometry => {}
        md::Command::SetStreamOutputTargets { targets } => {
            match targets.first().and_then(|target| *target) {
                Some(target) => {
                    state.so_slot0 = Some(target.buffer);
                    if target.offset != u32::MAX {
                        state.filled_vertices.insert(target.buffer, 0);
                        effects.resets.push(target.buffer);
                    }
                }
                None => state.so_slot0 = None,
            }
        }
        md::Command::ClearState => {
            state.gs = None;
            state.so_slot0 = None;
        }
        md::Command::ExecuteCommandList {
            list,
            restore_state,
        } => {
            if depth >= 8 {
                return Err(windows_error(
                    "Direct3D 11 command list nesting exceeds 8 levels",
                ));
            }
            let definition = capture.command_lists.get(list).ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 command list {} is missing in capture",
                    list.raw()
                ))
            })?;
            let mut inner_state = state.clone();
            let mut inner = ProbeEffects::default();
            for inner_command in &definition.commands {
                if is_draw_command(inner_command) {
                    if let Some(vertices_per_primitive) =
                        stream_output_vertices_per_primitive(capture, inner_state.gs)?
                        && let Some(buffer) = inner_state.so_slot0
                    {
                        inner.stream_writes.push((buffer, vertices_per_primitive));
                    }
                } else {
                    apply_probe_state(
                        &mut inner_state,
                        &mut inner,
                        capture,
                        inner_command,
                        depth + 1,
                    )?;
                }
            }
            let reset_buffers = inner.resets.clone();
            effects.stream_writes.extend(inner.stream_writes);
            effects.resets.extend(inner.resets);
            if *restore_state {
                for buffer in reset_buffers {
                    if let Some(value) = inner_state.filled_vertices.get(&buffer).copied() {
                        state.filled_vertices.insert(buffer, value);
                    }
                }
            } else {
                *state = inner_state;
            }
        }
        _ => {}
    }
    if is_draw_command(command)
        && let Some(vertices_per_primitive) =
            stream_output_vertices_per_primitive(capture, state.gs)?
        && let Some(buffer) = state.so_slot0
    {
        effects.stream_writes.push((buffer, vertices_per_primitive));
    }
    Ok(())
}

fn wait_so_statistics(context: &ID3D11DeviceContext, query: &ID3D11Query) -> Result<u64, Error> {
    let context_raw = Interface::as_raw(context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    unsafe { (vtable.Flush)(context_raw) };
    let mut statistics = D3D11_QUERY_DATA_SO_STATISTICS::default();
    let size = u32::try_from(std::mem::size_of::<D3D11_QUERY_DATA_SO_STATISTICS>())
        .expect("Direct3D 11 stream output statistics fit u32");
    loop {
        let result = unsafe {
            (vtable.GetData)(
                context_raw,
                Interface::as_raw(query),
                (&mut statistics as *mut D3D11_QUERY_DATA_SO_STATISTICS).cast::<c_void>(),
                size,
                0,
            )
        };
        if result.0 == 0 {
            return Ok(statistics.NumPrimitivesWritten);
        }
        if result.0 == 1 {
            std::thread::sleep(Duration::from_micros(10));
            continue;
        }
        return Err(windows_error(format!(
            "Direct3D 11 stream output statistics query failed: 0x{:08x}",
            result.0
        )));
    }
}

fn probe_stream_output_vertices(
    scene: &mut Scene,
    capture: &Capture,
    context: &ID3D11DeviceContext,
    query: &ID3D11Query,
    commands: &[md::Command],
) -> Result<BTreeMap<ObjectId, u64>, Error> {
    let context_raw = Interface::as_raw(context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    let mut state = ProbeState::default();
    for command in commands {
        match command {
            md::Command::ExecuteCommandList { restore_state, .. } => {
                let mut simulated = state.clone();
                let mut effects = ProbeEffects::default();
                apply_probe_state(&mut simulated, &mut effects, capture, command, 0)?;
                let mut queried = false;
                if !effects.stream_writes.is_empty() {
                    if !effects.resets.is_empty() {
                        return Err(windows_error(
                            "Direct3D 11 command list resets stream output targets while writing stream output, so DrawAuto vertex count cannot be decoded",
                        ));
                    }
                    let first = effects.stream_writes[0];
                    if effects
                        .stream_writes
                        .iter()
                        .any(|candidate| *candidate != first)
                    {
                        return Err(windows_error(
                            "Direct3D 11 command list writes stream output through multiple targets or topologies, so DrawAuto vertex count cannot be decoded",
                        ));
                    }
                    unsafe { (vtable.Begin)(context_raw, Interface::as_raw(query)) };
                    scene.execute_commands(
                        capture,
                        context,
                        std::slice::from_ref(command),
                        None,
                        None,
                        None,
                    )?;
                    unsafe { (vtable.End)(context_raw, Interface::as_raw(query)) };
                    let primitives = wait_so_statistics(context, query)?;
                    let vertices = primitives.checked_mul(u64::from(first.1)).ok_or_else(|| {
                        windows_error("Direct3D 11 DrawAuto vertex count overflow")
                    })?;
                    *simulated.filled_vertices.entry(first.0).or_insert(0) += vertices;
                    queried = true;
                }
                if !queried {
                    scene.execute_commands(
                        capture,
                        context,
                        std::slice::from_ref(command),
                        None,
                        None,
                        None,
                    )?;
                }
                if *restore_state {
                    state.filled_vertices = simulated.filled_vertices;
                } else {
                    state = simulated;
                }
            }
            _ if is_draw_command(command) => {
                if let Some(vertices_per_primitive) =
                    stream_output_vertices_per_primitive(capture, state.gs)?
                    && let Some(buffer) = state.so_slot0
                {
                    unsafe { (vtable.Begin)(context_raw, Interface::as_raw(query)) };
                    scene.execute_commands(
                        capture,
                        context,
                        std::slice::from_ref(command),
                        None,
                        None,
                        None,
                    )?;
                    unsafe { (vtable.End)(context_raw, Interface::as_raw(query)) };
                    let primitives = wait_so_statistics(context, query)?;
                    let vertices = primitives
                        .checked_mul(u64::from(vertices_per_primitive))
                        .ok_or_else(|| {
                            windows_error("Direct3D 11 DrawAuto vertex count overflow")
                        })?;
                    *state.filled_vertices.entry(buffer).or_insert(0) += vertices;
                } else {
                    scene.execute_commands(
                        capture,
                        context,
                        std::slice::from_ref(command),
                        None,
                        None,
                        None,
                    )?;
                }
            }
            _ => {
                let mut effects = ProbeEffects::default();
                apply_probe_state(&mut state, &mut effects, capture, command, 0)?;
                scene.execute_commands(
                    capture,
                    context,
                    std::slice::from_ref(command),
                    None,
                    None,
                    None,
                )?;
            }
        }
    }
    Ok(state.filled_vertices)
}

pub fn read_stream_output_vertices(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
) -> Result<BTreeMap<ObjectId, u64>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let mut scene = Scene::new(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let query_desc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_SO_STATISTICS_STREAM0,
        MiscFlags: 0,
    };
    let mut query: Option<ID3D11Query> = None;
    unsafe {
        scene
            .device
            .CreateQuery(&query_desc, Some(&mut query))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 stream output statistics query creation failed: {error}"
                ))
            })?;
    }
    let query = query.ok_or_else(|| {
        windows_error("Direct3D 11 stream output statistics query creation returned no query")
    })?;
    let context = scene.context.clone();
    let limit = usize::try_from(event.saturating_sub(1))
        .unwrap_or(usize::MAX)
        .min(frame_entry.commands.len());
    let vertices = probe_stream_output_vertices(
        &mut scene,
        capture,
        &context,
        &query,
        &frame_entry.commands[..limit],
    )?;
    let context_raw = Interface::as_raw(&context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    unsafe { (vtable.Flush)(context_raw) };
    Ok(vertices)
}

fn flush_context(context: &ID3D11DeviceContext) {
    let raw = Interface::as_raw(context);
    let vtable = unsafe { &**(raw as *const *const ID3D11DeviceContext_Vtbl) };
    unsafe { (vtable.Flush)(raw) };
}

fn read_scene_contents(
    scene: &Scene,
    resources: &[ObjectId],
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let mut result = BTreeMap::new();
    for &resource in resources {
        if result.contains_key(&resource) {
            continue;
        }
        let desc = scene.descriptor(resource)?.clone();
        if !content::content_readable(&desc) {
            return Err(windows_error(format!(
                "Direct3D 11 resource {} has no readable content",
                resource.raw()
            )));
        }
        let raw = scene.resource_raw(resource)?;
        let data = unsafe { content::read_contents(&scene.device, &scene.context, raw, &desc) }
            .map_err(|message| {
                windows_error(format!(
                    "Direct3D 11 replay could not read resource {} content: {message}",
                    resource.raw()
                ))
            })?;
        result.insert(resource, data);
    }
    Ok(result)
}

pub fn replay(
    capture: &Capture,
    frame: u32,
    options: &ReplayOptions,
) -> Result<ReplayOutcome, Error> {
    if options.boundary.is_some()
        && capture
            .event_edits
            .keys()
            .any(|(edit_frame, _, _)| *edit_frame == frame)
    {
        return Err(windows_error(
            "content edits by event cannot be combined with a replay boundary",
        ));
    }
    if let Some(variant) = options.variant
        && options.boundary != Some(variant.event)
    {
        return Err(windows_error(
            "a replay variant requires a replay boundary at the variant event",
        ));
    }
    let frame_entry = capture.check_replayable(frame)?;
    let mut scene = Scene::new(capture, options.validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let mut edits: EventEditMap<'_> = BTreeMap::new();
    if options.boundary.is_none() {
        for ((edit_frame, event, resource), data) in &capture.event_edits {
            if *edit_frame == frame {
                edits
                    .entry(*event)
                    .or_default()
                    .push((*resource, data.as_slice()));
            }
        }
    }
    let context = scene.context.clone();
    let limit = options.boundary.map(|boundary| {
        usize::try_from(boundary)
            .unwrap_or(usize::MAX)
            .min(frame_entry.commands.len())
    });
    scene.execute_commands(
        capture,
        &context,
        &frame_entry.commands,
        (!edits.is_empty()).then_some(&edits),
        limit,
        options.variant,
    )?;
    flush_context(&context);
    let requested: BTreeSet<ObjectId> = options.readback.iter().copied().collect();
    let requested_ids: Vec<ObjectId> = requested.iter().copied().collect();
    let (mut comparison, readback) = if options.boundary.is_some() {
        let actual = read_scene_contents(&scene, &requested_ids)?;
        (
            Comparison {
                identical: true,
                ..Default::default()
            },
            actual,
        )
    } else {
        let mut ids: BTreeSet<ObjectId> = requested.clone();
        if options.compare {
            ids.extend(
                capture
                    .contents
                    .keys()
                    .filter(|(candidate, _, stage)| {
                        *candidate == frame && *stage == lampas_model::ContentStage::End
                    })
                    .map(|(_, resource, _)| *resource),
            );
        }
        let ids: Vec<ObjectId> = ids.into_iter().collect();
        let actual = read_scene_contents(&scene, &ids)?;
        let mut comparison = Comparison {
            identical: true,
            ..Default::default()
        };
        if options.compare {
            for id in ids {
                let Some(captured) = capture.content(frame, id, lampas_model::ContentStage::End)
                else {
                    continue;
                };
                let Some(actual_data) = actual.get(&id) else {
                    continue;
                };
                comparison.resources += 1;
                comparison.bytes += actual_data.len() as u64;
                if actual_data.as_slice() != captured {
                    comparison.identical = false;
                    let differing = actual_data
                        .iter()
                        .zip(captured.iter())
                        .filter(|(left, right)| left != right)
                        .count() as u64
                        + actual_data.len().abs_diff(captured.len()) as u64;
                    comparison.differing += differing;
                    comparison.differing_resources.push(id.raw());
                }
            }
        }
        let readback = requested
            .iter()
            .filter_map(|id| actual.get(id).map(|data| (*id, data.clone())))
            .collect();
        (comparison, readback)
    };
    comparison.validation = scene.validation();
    Ok(ReplayOutcome {
        comparison,
        readback,
    })
}

pub fn profile(capture: &Capture, frame: u32, validate: bool) -> Result<Profile, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let started = Instant::now();
    let phase_started = Instant::now();
    let mut scene = Scene::new(capture, validate)?;
    let create_nanos = phase_started.elapsed().as_nanos() as u64;
    let phase_started = Instant::now();
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let upload_nanos = phase_started.elapsed().as_nanos() as u64;
    let phase_started = Instant::now();
    let context = scene.context.clone();
    scene.execute_commands(capture, &context, &frame_entry.commands, None, None, None)?;
    let commands_nanos = phase_started.elapsed().as_nanos() as u64;
    let validation = scene.validation();
    Ok(Profile {
        frame,
        phases: vec![
            ProfilePhase {
                name: "recreate",
                nanos: create_nanos,
            },
            ProfilePhase {
                name: "upload",
                nanos: upload_nanos,
            },
            ProfilePhase {
                name: "commands",
                nanos: commands_nanos,
            },
        ],
        commands: frame_entry.commands.len(),
        resources: capture.resources.len(),
        submissions: 1,
        total_nanos: started.elapsed().as_nanos() as u64,
        validation,
    })
}
