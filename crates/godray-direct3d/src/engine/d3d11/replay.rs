use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{CString, c_void};
use std::mem::ManuallyDrop;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use godray_core::{GraphicsApi, ObjectId};
use godray_model::capability::{CapabilityAction, CapabilityDiagnostic};
use godray_model::d3d11 as md;
use godray_model::profile::{ProfileKind, ProfileSample, pipeline_statistics};
use windows::Win32::Foundation::{HANDLE, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_PRIMITIVE_TOPOLOGY,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_COLOR_SPACE_TYPE, DXGI_FORMAT};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_HDR_METADATA_TYPE, IDXGIAdapter,
    IDXGIFactory4,
};
use windows::core::{BOOL, GUID, Interface, PCSTR, PCWSTR};

use super::query::{begin_query_guard, create_query, end_query_guard, flush_context, wait_query};
use super::{content, msaa, translate};
use crate::Error;
use crate::d3d11::{Capture, planar_layout};
use crate::engine::{
    Comparison, ComparisonDifference, PixelProbeEvent, PixelProbeOutcome, PixelProbeTarget,
    PixelVariantPixels, Profile, ProfilePhase, ReplayOptions, ReplayOutcome, ReplayVariant,
    ReplayVariantKind, ValidationReport,
};

pub(super) fn windows_error(message: impl Into<String>) -> Error {
    Error::Windows(message.into())
}

pub(super) fn execute_frame(
    scene: &mut Scene,
    capture: &Capture,
    commands: &[md::Command],
) -> Result<(), Error> {
    let context = scene.context.clone();
    scene.execute_commands(capture, &context, commands, None, None, None)?;
    flush_context(&context);
    Ok(())
}

const SHARED_RESOURCE_FLAGS: u32 = 0x2 | 0x100 | 0x800 | 0x100000 | 0x200000;

pub(super) type EventEditMap<'a> = BTreeMap<u32, Vec<(ObjectId, &'a [u8])>>;

fn view_cast_typeless(format: u32) -> Option<u32> {
    match format {
        27..=29 => Some(27),
        87 | 90 | 91 => Some(90),
        _ => None,
    }
}

fn replay_resource_desc(
    capture: &Capture,
    id: ObjectId,
    desc: &md::ResourceDesc,
    standard_swizzle: bool,
    has_device3: bool,
    warnings: &mut Vec<String>,
    capabilities: &mut Vec<CapabilityDiagnostic>,
) -> md::ResourceDesc {
    let mut desc = desc.clone();
    match &mut desc.kind {
        md::ResourceKind::Buffer(buffer) => buffer.misc_flags &= !SHARED_RESOURCE_FLAGS,
        md::ResourceKind::Texture1D(texture) => texture.misc_flags &= !SHARED_RESOURCE_FLAGS,
        md::ResourceKind::Texture2D(texture) => {
            texture.misc_flags &= !SHARED_RESOURCE_FLAGS;
            let family = view_cast_typeless(texture.format);
            let needs_typeless = family.is_some()
                && capture.views.values().any(|view| {
                    view.resource == id
                        && view.desc.format != texture.format
                        && view_cast_typeless(view.desc.format) == family
                });
            if needs_typeless && let Some(typeless) = family {
                texture.format = typeless;
            }
            downgrade_texture_layout(
                id,
                texture,
                standard_swizzle,
                has_device3,
                warnings,
                capabilities,
            );
        }
        md::ResourceKind::Texture3D(texture) => {
            texture.misc_flags &= !SHARED_RESOURCE_FLAGS;
            downgrade_texture_layout_3d(
                id,
                texture,
                standard_swizzle,
                has_device3,
                warnings,
                capabilities,
            );
        }
    }
    desc
}

fn downgrade_texture_layout(
    id: ObjectId,
    texture: &mut md::Texture2DDesc,
    standard_swizzle: bool,
    has_device3: bool,
    warnings: &mut Vec<String>,
    capabilities: &mut Vec<CapabilityDiagnostic>,
) {
    if texture.layout == md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
        && (!standard_swizzle || !has_device3)
    {
        if !warnings
            .iter()
            .any(|warning| warning.contains("standard swizzle"))
        {
            let message = "replay device does not support the Direct3D 11 64KB standard swizzle texture layout, so standard swizzle textures were recreated with layout UNDEFINED and their captured content uploaded linearly";
            warnings.push(message.to_owned());
            capabilities.push(CapabilityDiagnostic::degraded(
                GraphicsApi::Direct3D11,
                "standard-swizzle",
                "64KB standard swizzle texture layout",
                CapabilityAction::ClearFeature,
                message,
            ));
        }
        texture.layout = md::TEXTURE_LAYOUT_UNDEFINED;
        if texture.usage == D3D11_USAGE_DEFAULT.0 as u32 {
            texture.cpu_access_flags = 0;
        }
    } else if texture.layout != md::TEXTURE_LAYOUT_UNDEFINED && !has_device3 {
        let message = format!(
            "replay device does not expose ID3D11Device3, so texture {id} was recreated with layout UNDEFINED"
        );
        warnings.push(message.clone());
        capabilities.push(CapabilityDiagnostic::degraded(
            GraphicsApi::Direct3D11,
            "texture-layout-device3",
            format!("texture {id}"),
            CapabilityAction::ClearFeature,
            message,
        ));
        texture.layout = md::TEXTURE_LAYOUT_UNDEFINED;
    }
}

fn downgrade_texture_layout_3d(
    id: ObjectId,
    texture: &mut md::Texture3DDesc,
    standard_swizzle: bool,
    has_device3: bool,
    warnings: &mut Vec<String>,
    capabilities: &mut Vec<CapabilityDiagnostic>,
) {
    if texture.layout == md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
        && (!standard_swizzle || !has_device3)
    {
        if !warnings
            .iter()
            .any(|warning| warning.contains("standard swizzle"))
        {
            let message = "replay device does not support the Direct3D 11 64KB standard swizzle texture layout, so standard swizzle textures were recreated with layout UNDEFINED and their captured content uploaded linearly";
            warnings.push(message.to_owned());
            capabilities.push(CapabilityDiagnostic::degraded(
                GraphicsApi::Direct3D11,
                "standard-swizzle",
                "64KB standard swizzle texture layout",
                CapabilityAction::ClearFeature,
                message,
            ));
        }
        texture.layout = md::TEXTURE_LAYOUT_UNDEFINED;
        if texture.usage == D3D11_USAGE_DEFAULT.0 as u32 {
            texture.cpu_access_flags = 0;
        }
    } else if texture.layout != md::TEXTURE_LAYOUT_UNDEFINED && !has_device3 {
        let message = format!(
            "replay device does not expose ID3D11Device3, so texture3d {id} was recreated with layout UNDEFINED"
        );
        warnings.push(message.clone());
        capabilities.push(CapabilityDiagnostic::degraded(
            GraphicsApi::Direct3D11,
            "texture-layout-device3",
            format!("texture3d {id}"),
            CapabilityAction::ClearFeature,
            message,
        ));
        texture.layout = md::TEXTURE_LAYOUT_UNDEFINED;
    }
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

fn state_handle_raw(handle: &StateHandle) -> *mut std::ffi::c_void {
    match handle {
        StateHandle::Rasterizer(state) => Interface::as_raw(state),
        StateHandle::DepthStencil(state) => Interface::as_raw(state),
        StateHandle::Blend(state) => Interface::as_raw(state),
        StateHandle::Sampler(state) => Interface::as_raw(state),
    }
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

#[derive(Clone)]
struct BoundState {
    depth_stencil: Option<ObjectId>,
    rasterizer: Option<ObjectId>,
    blend: Option<ObjectId>,
    blend_factor: [f32; 4],
    sample_mask: u32,
    stencil_ref: u32,
    shaders: [Option<ObjectId>; 6],
    shader_instances: [Vec<Option<ObjectId>>; 6],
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
            shaders: [None; 6],
            shader_instances: std::array::from_fn(|_| Vec::new()),
        }
    }
}

impl BoundState {
    fn instances(&self, stage: md::ShaderStage) -> &[Option<ObjectId>] {
        &self.shader_instances[stage.code() as usize]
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

pub(super) struct SceneProbe {
    pub(super) stage: md::ShaderStage,
    pub(super) shader: ObjectId,
    pub(super) alternate: *mut c_void,
    pub(super) uav: ID3D11UnorderedAccessView,
    pub(super) slot: u32,
    pub(super) event: usize,
}

pub(super) struct SceneOverdrawBatchProbe {
    pub(super) shader: Option<ObjectId>,
    pub(super) alternate: *mut c_void,
    pub(super) slot: u32,
}

pub(super) struct SceneOverdrawBatch {
    pub(super) uav: ID3D11UnorderedAccessView,
    pub(super) probes: BTreeMap<u32, SceneOverdrawBatchProbe>,
}

pub(super) struct SceneAccessBatchStage {
    pub(super) stage: md::ShaderStage,
    pub(super) shader: ObjectId,
    pub(super) alternate: *mut c_void,
    pub(super) slot: u32,
}

pub(super) struct SceneAccessBatch {
    pub(super) uav: ID3D11UnorderedAccessView,
    pub(super) events: BTreeMap<u32, Vec<SceneAccessBatchStage>>,
}

struct HistoryEventConfig {
    targets: Vec<PixelProbeTarget>,
    variants: Vec<ReplayVariantKind>,
}

struct SceneHistoryBatch {
    events: BTreeMap<u32, HistoryEventConfig>,
    pixels: BTreeMap<(u32, ObjectId), Vec<u8>>,
    variants: BTreeMap<u32, Vec<PixelVariantPixels>>,
}

struct RenderTargetCopy {
    resource: ID3D11Resource,
    copy: ID3D11Resource,
}

struct AccessBatchRestore {
    shaders: Vec<(md::ShaderStage, *mut c_void, Vec<*mut c_void>)>,
    compute: bool,
    start_slot: u32,
    old_views: Vec<Option<ID3D11UnorderedAccessView>>,
}

fn released_raw<T: Interface>(value: Option<T>) -> *mut c_void {
    match value {
        Some(value) => Interface::as_raw(&value),
        None => std::ptr::null_mut(),
    }
}

fn stage_index(stage: md::ShaderStage) -> usize {
    stage.code() as usize
}

struct ContextRestore {
    input_layout: Option<*mut c_void>,
    vertex_buffers: Option<(Vec<*mut c_void>, Vec<u32>, Vec<u32>)>,
    index_buffer: Option<(*mut c_void, u32, u32)>,
    topology: Option<u32>,
    shaders: [Option<*mut c_void>; 6],
    constant_buffers: [BTreeMap<u32, *mut c_void>; 6],
    shader_resources: [BTreeMap<u32, *mut c_void>; 6],
    samplers: [BTreeMap<u32, *mut c_void>; 6],
    cs_uavs: BTreeMap<u32, *mut c_void>,
    om_uavs: BTreeMap<u32, *mut c_void>,
    render_targets: Option<(Vec<*mut c_void>, *mut c_void)>,
    blend: Option<(*mut c_void, [f32; 4], u32)>,
    depth_stencil: Option<(*mut c_void, u32)>,
    rasterizer: Option<*mut c_void>,
    viewports: Option<Vec<D3D11_VIEWPORT>>,
    scissors: Option<Vec<RECT>>,
    stream_output: Option<(Vec<*mut c_void>, Vec<u32>)>,
    predication: Option<(*mut c_void, bool)>,
}

impl Default for ContextRestore {
    fn default() -> Self {
        Self {
            input_layout: None,
            vertex_buffers: None,
            index_buffer: None,
            topology: None,
            shaders: [None; 6],
            constant_buffers: std::array::from_fn(|_| BTreeMap::new()),
            shader_resources: std::array::from_fn(|_| BTreeMap::new()),
            samplers: std::array::from_fn(|_| BTreeMap::new()),
            cs_uavs: BTreeMap::new(),
            om_uavs: BTreeMap::new(),
            render_targets: None,
            blend: None,
            depth_stencil: None,
            rasterizer: None,
            viewports: None,
            scissors: None,
            stream_output: None,
            predication: None,
        }
    }
}

impl ContextRestore {
    fn capture_shader(&mut self, context: &ID3D11DeviceContext, stage: md::ShaderStage) {
        let index = stage_index(stage);
        if self.shaders[index].is_some() {
            return;
        }
        let raw = unsafe {
            match stage {
                md::ShaderStage::Vertex => {
                    let mut value: Option<ID3D11VertexShader> = None;
                    context.VSGetShader(&mut value, None, None);
                    released_raw(value)
                }
                md::ShaderStage::Pixel => {
                    let mut value: Option<ID3D11PixelShader> = None;
                    context.PSGetShader(&mut value, None, None);
                    released_raw(value)
                }
                md::ShaderStage::Compute => {
                    let mut value: Option<ID3D11ComputeShader> = None;
                    context.CSGetShader(&mut value, None, None);
                    released_raw(value)
                }
                md::ShaderStage::Geometry => {
                    let mut value: Option<ID3D11GeometryShader> = None;
                    context.GSGetShader(&mut value, None, None);
                    released_raw(value)
                }
                md::ShaderStage::Hull => {
                    let mut value: Option<ID3D11HullShader> = None;
                    context.HSGetShader(&mut value, None, None);
                    released_raw(value)
                }
                md::ShaderStage::Domain => {
                    let mut value: Option<ID3D11DomainShader> = None;
                    context.DSGetShader(&mut value, None, None);
                    released_raw(value)
                }
            }
        };
        self.shaders[index] = Some(raw);
    }

    fn capture_buffers(
        &mut self,
        context: &ID3D11DeviceContext,
        stage: md::ShaderStage,
        start_slot: u32,
        count: usize,
    ) {
        let index = stage_index(stage);
        for offset in 0..count {
            let slot = start_slot + offset as u32;
            if self.constant_buffers[index].contains_key(&slot) {
                continue;
            }
            let mut values: [Option<ID3D11Buffer>; 1] = [None];
            unsafe {
                match stage {
                    md::ShaderStage::Vertex => {
                        context.VSGetConstantBuffers(slot, Some(&mut values))
                    }
                    md::ShaderStage::Pixel => context.PSGetConstantBuffers(slot, Some(&mut values)),
                    md::ShaderStage::Compute => {
                        context.CSGetConstantBuffers(slot, Some(&mut values))
                    }
                    md::ShaderStage::Geometry => {
                        context.GSGetConstantBuffers(slot, Some(&mut values))
                    }
                    md::ShaderStage::Hull => context.HSGetConstantBuffers(slot, Some(&mut values)),
                    md::ShaderStage::Domain => {
                        context.DSGetConstantBuffers(slot, Some(&mut values))
                    }
                }
            };
            self.constant_buffers[index].insert(slot, released_raw(values[0].take()));
        }
    }

    fn capture_views(
        &mut self,
        context: &ID3D11DeviceContext,
        stage: md::ShaderStage,
        start_slot: u32,
        count: usize,
    ) {
        let index = stage_index(stage);
        for offset in 0..count {
            let slot = start_slot + offset as u32;
            if self.shader_resources[index].contains_key(&slot) {
                continue;
            }
            let mut values: [Option<ID3D11ShaderResourceView>; 1] = [None];
            unsafe {
                match stage {
                    md::ShaderStage::Vertex => {
                        context.VSGetShaderResources(slot, Some(&mut values))
                    }
                    md::ShaderStage::Pixel => context.PSGetShaderResources(slot, Some(&mut values)),
                    md::ShaderStage::Compute => {
                        context.CSGetShaderResources(slot, Some(&mut values))
                    }
                    md::ShaderStage::Geometry => {
                        context.GSGetShaderResources(slot, Some(&mut values))
                    }
                    md::ShaderStage::Hull => context.HSGetShaderResources(slot, Some(&mut values)),
                    md::ShaderStage::Domain => {
                        context.DSGetShaderResources(slot, Some(&mut values))
                    }
                }
            };
            self.shader_resources[index].insert(slot, released_raw(values[0].take()));
        }
    }

    fn capture_samplers(
        &mut self,
        context: &ID3D11DeviceContext,
        stage: md::ShaderStage,
        start_slot: u32,
        count: usize,
    ) {
        let index = stage_index(stage);
        for offset in 0..count {
            let slot = start_slot + offset as u32;
            if self.samplers[index].contains_key(&slot) {
                continue;
            }
            let mut values: [Option<ID3D11SamplerState>; 1] = [None];
            unsafe {
                match stage {
                    md::ShaderStage::Vertex => context.VSGetSamplers(slot, Some(&mut values)),
                    md::ShaderStage::Pixel => context.PSGetSamplers(slot, Some(&mut values)),
                    md::ShaderStage::Compute => context.CSGetSamplers(slot, Some(&mut values)),
                    md::ShaderStage::Geometry => context.GSGetSamplers(slot, Some(&mut values)),
                    md::ShaderStage::Hull => context.HSGetSamplers(slot, Some(&mut values)),
                    md::ShaderStage::Domain => context.DSGetSamplers(slot, Some(&mut values)),
                }
            };
            self.samplers[index].insert(slot, released_raw(values[0].take()));
        }
    }

    fn capture_cs_uav(
        &mut self,
        context_raw: *mut c_void,
        vtable: &ID3D11DeviceContext_Vtbl,
        slot: u32,
    ) {
        if self.cs_uavs.contains_key(&slot) {
            return;
        }
        let mut raw: *mut c_void = std::ptr::null_mut();
        unsafe {
            (vtable.CSGetUnorderedAccessViews)(context_raw, slot, 1, &mut raw);
            if !raw.is_null() {
                drop(ID3D11UnorderedAccessView::from_raw(raw));
            }
        }
        self.cs_uavs.insert(slot, raw);
    }

    fn capture_om_uav(
        &mut self,
        context_raw: *mut c_void,
        vtable: &ID3D11DeviceContext_Vtbl,
        slot: u32,
    ) {
        if self.om_uavs.contains_key(&slot) {
            return;
        }
        let mut raw: *mut c_void = std::ptr::null_mut();
        unsafe {
            (vtable.OMGetRenderTargetsAndUnorderedAccessViews)(
                context_raw,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                slot,
                1,
                &mut raw,
            );
            if !raw.is_null() {
                drop(ID3D11UnorderedAccessView::from_raw(raw));
            }
        }
        self.om_uavs.insert(slot, raw);
    }

    fn capture_for(
        &mut self,
        context: &ID3D11DeviceContext,
        context_raw: *mut c_void,
        vtable: &ID3D11DeviceContext_Vtbl,
        command: &md::Command,
    ) {
        match command {
            md::Command::SetInputLayout(_) => {
                if self.input_layout.is_none() {
                    let layout = unsafe { context.IAGetInputLayout() }.ok();
                    self.input_layout = Some(released_raw(layout));
                }
            }
            md::Command::SetVertexBuffers { .. } => {
                if self.vertex_buffers.is_none() {
                    let mut buffers: [Option<ID3D11Buffer>;
                        D3D11_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT as usize] =
                        std::array::from_fn(|_| None);
                    let mut strides = [0u32; D3D11_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT as usize];
                    let mut offsets = [0u32; D3D11_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT as usize];
                    unsafe {
                        context.IAGetVertexBuffers(
                            0,
                            D3D11_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT,
                            Some(buffers.as_mut_ptr()),
                            Some(strides.as_mut_ptr()),
                            Some(offsets.as_mut_ptr()),
                        );
                    }
                    let pointers = buffers
                        .iter_mut()
                        .map(|buffer| released_raw(buffer.take()))
                        .collect();
                    self.vertex_buffers = Some((pointers, strides.to_vec(), offsets.to_vec()));
                }
            }
            md::Command::SetIndexBuffer { .. } => {
                if self.index_buffer.is_none() {
                    let mut buffer: Option<ID3D11Buffer> = None;
                    let mut format = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(0);
                    let mut offset = 0u32;
                    unsafe {
                        context.IAGetIndexBuffer(
                            Some(std::ptr::from_mut(&mut buffer)),
                            Some(std::ptr::from_mut(&mut format)),
                            Some(std::ptr::from_mut(&mut offset)),
                        );
                    }
                    self.index_buffer = Some((released_raw(buffer), format.0 as u32, offset));
                }
            }
            md::Command::SetPrimitiveTopology(_) => {
                if self.topology.is_none() {
                    self.topology = Some(unsafe { context.IAGetPrimitiveTopology() }.0 as u32);
                }
            }
            md::Command::SetShader { stage, .. } => self.capture_shader(context, *stage),
            md::Command::SetConstantBuffers {
                stage,
                start_slot,
                buffers,
            } => self.capture_buffers(context, *stage, *start_slot, buffers.len()),
            md::Command::SetConstantBufferRanges {
                stage,
                start_slot,
                buffers,
                ..
            } => self.capture_buffers(context, *stage, *start_slot, buffers.len()),
            md::Command::SetShaderResources {
                stage,
                start_slot,
                views,
            } => self.capture_views(context, *stage, *start_slot, views.len()),
            md::Command::SetSamplers {
                stage,
                start_slot,
                samplers,
            } => self.capture_samplers(context, *stage, *start_slot, samplers.len()),
            md::Command::SetUnorderedAccessViews {
                start_slot, views, ..
            } => {
                for offset in 0..views.len() {
                    self.capture_cs_uav(context_raw, vtable, *start_slot + offset as u32);
                }
            }
            md::Command::SetRenderTargets { .. }
            | md::Command::SetRenderTargetsAndUnorderedAccessViews {
                render_targets: Some(_),
                ..
            } if self.render_targets.is_none() => {
                let mut targets: [Option<ID3D11RenderTargetView>;
                    D3D11_SIMULTANEOUS_RENDER_TARGET_COUNT as usize] =
                    std::array::from_fn(|_| None);
                let mut depth: Option<ID3D11DepthStencilView> = None;
                unsafe {
                    context.OMGetRenderTargets(
                        Some(&mut targets[..]),
                        Some(std::ptr::from_mut(&mut depth)),
                    );
                }
                let pointers = targets
                    .iter_mut()
                    .map(|target| released_raw(target.take()))
                    .collect();
                self.render_targets = Some((pointers, released_raw(depth)));
            }
            _ => {}
        }
        if let md::Command::SetRenderTargetsAndUnorderedAccessViews {
            uavs: Some(uavs),
            uav_start_slot,
            ..
        } = command
        {
            for offset in 0..uavs.len() {
                self.capture_om_uav(context_raw, vtable, *uav_start_slot + offset as u32);
            }
        }
        match command {
            md::Command::SetBlendState { .. } => {
                if self.blend.is_none() {
                    let mut state: Option<ID3D11BlendState> = None;
                    let mut factor = [0.0f32; 4];
                    let mut sample_mask = 0u32;
                    unsafe {
                        context.OMGetBlendState(
                            Some(std::ptr::from_mut(&mut state)),
                            Some(&mut factor),
                            Some(std::ptr::from_mut(&mut sample_mask)),
                        );
                    }
                    self.blend = Some((released_raw(state), factor, sample_mask));
                }
            }
            md::Command::SetDepthStencilState { .. } => {
                if self.depth_stencil.is_none() {
                    let mut state: Option<ID3D11DepthStencilState> = None;
                    let mut stencil_ref = 0u32;
                    unsafe {
                        context.OMGetDepthStencilState(
                            Some(std::ptr::from_mut(&mut state)),
                            Some(std::ptr::from_mut(&mut stencil_ref)),
                        );
                    }
                    self.depth_stencil = Some((released_raw(state), stencil_ref));
                }
            }
            md::Command::SetRasterizerState(_) => {
                if self.rasterizer.is_none() {
                    let state = unsafe { context.RSGetState() }.ok();
                    self.rasterizer = Some(released_raw(state));
                }
            }
            md::Command::SetViewports(_) => {
                if self.viewports.is_none() {
                    let mut viewports = [D3D11_VIEWPORT::default(); 16];
                    let mut count = viewports.len() as u32;
                    unsafe {
                        context.RSGetViewports(&mut count, Some(viewports.as_mut_ptr()));
                    }
                    let count = (count as usize).min(viewports.len());
                    self.viewports = Some(viewports[..count].to_vec());
                }
            }
            md::Command::SetScissorRects(_) => {
                if self.scissors.is_none() {
                    let mut rects = [RECT::default(); 16];
                    let mut count = rects.len() as u32;
                    unsafe {
                        context.RSGetScissorRects(&mut count, Some(rects.as_mut_ptr()));
                    }
                    let count = (count as usize).min(rects.len());
                    self.scissors = Some(rects[..count].to_vec());
                }
            }
            md::Command::SetStreamOutputTargets { .. } => {
                if self.stream_output.is_none() {
                    let mut buffers = vec![std::ptr::null_mut(); 4];
                    let offsets = vec![0u32; 4];
                    unsafe {
                        (vtable.SOGetTargets)(context_raw, 4, buffers.as_mut_ptr());
                    }
                    for buffer in &mut buffers {
                        if !buffer.is_null() {
                            drop(unsafe { ID3D11Buffer::from_raw(*buffer) });
                        }
                    }
                    self.stream_output = Some((buffers, offsets));
                }
            }
            md::Command::SetPredication { .. } => {
                if self.predication.is_none() {
                    let mut predicate: Option<ID3D11Predicate> = None;
                    let mut value = BOOL(0);
                    unsafe {
                        context.GetPredication(
                            Some(std::ptr::from_mut(&mut predicate)),
                            Some(std::ptr::from_mut(&mut value)),
                        );
                    }
                    self.predication = Some((released_raw(predicate), value.as_bool()));
                }
            }
            md::Command::ClearState | md::Command::ExecuteCommandList { .. } => {
                self.capture_all(context, context_raw, vtable);
            }
            _ => {}
        }
    }

    fn capture_all(
        &mut self,
        context: &ID3D11DeviceContext,
        context_raw: *mut c_void,
        vtable: &ID3D11DeviceContext_Vtbl,
    ) {
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetInputLayout(None),
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetVertexBuffers {
                start_slot: 0,
                slots: Vec::new(),
            },
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetIndexBuffer {
                resource: None,
                format: 0,
                offset: 0,
            },
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetPrimitiveTopology(0),
        );
        for stage in [
            md::ShaderStage::Vertex,
            md::ShaderStage::Pixel,
            md::ShaderStage::Compute,
            md::ShaderStage::Geometry,
            md::ShaderStage::Hull,
            md::ShaderStage::Domain,
        ] {
            self.capture_shader(context, stage);
            self.capture_buffers(
                context,
                stage,
                0,
                D3D11_COMMONSHADER_CONSTANT_BUFFER_API_SLOT_COUNT as usize,
            );
            self.capture_views(
                context,
                stage,
                0,
                D3D11_COMMONSHADER_INPUT_RESOURCE_SLOT_COUNT as usize,
            );
            self.capture_samplers(
                context,
                stage,
                0,
                D3D11_COMMONSHADER_SAMPLER_SLOT_COUNT as usize,
            );
        }
        for slot in 0..D3D11_PS_CS_UAV_REGISTER_COUNT {
            self.capture_cs_uav(context_raw, vtable, slot);
        }
        for slot in 0..8 {
            self.capture_om_uav(context_raw, vtable, slot);
        }
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetRenderTargets {
                render_targets: Vec::new(),
                depth_stencil: None,
            },
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetBlendState {
                state: None,
                factor: [0.0; 4],
                sample_mask: 0,
            },
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetDepthStencilState {
                state: None,
                stencil_ref: 0,
            },
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetRasterizerState(None),
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetViewports(Vec::new()),
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetScissorRects(Vec::new()),
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetStreamOutputTargets {
                targets: Vec::new(),
            },
        );
        self.capture_for(
            context,
            context_raw,
            vtable,
            &md::Command::SetPredication {
                predicate: None,
                value: false,
            },
        );
    }

    unsafe fn restore(&self, context_raw: *mut c_void, vtable: &ID3D11DeviceContext_Vtbl) {
        if let Some(layout) = self.input_layout {
            unsafe { (vtable.IASetInputLayout)(context_raw, layout) };
        }
        if let Some((buffers, strides, offsets)) = &self.vertex_buffers {
            unsafe {
                (vtable.IASetVertexBuffers)(
                    context_raw,
                    0,
                    buffers.len() as u32,
                    buffers.as_ptr(),
                    strides.as_ptr(),
                    offsets.as_ptr(),
                );
            }
        }
        if let Some((buffer, format, offset)) = self.index_buffer {
            unsafe {
                (vtable.IASetIndexBuffer)(context_raw, buffer, DXGI_FORMAT(format as i32), offset);
            }
        }
        if let Some(topology) = self.topology {
            unsafe {
                (vtable.IASetPrimitiveTopology)(
                    context_raw,
                    windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(topology as i32),
                );
            }
        }
        for (index, shader) in self.shaders.iter().enumerate() {
            if let Some(raw) = shader {
                let stage = match index {
                    0 => md::ShaderStage::Vertex,
                    1 => md::ShaderStage::Pixel,
                    2 => md::ShaderStage::Compute,
                    3 => md::ShaderStage::Geometry,
                    4 => md::ShaderStage::Hull,
                    _ => md::ShaderStage::Domain,
                };
                unsafe {
                    set_context_shader(context_raw, vtable, stage, *raw, std::ptr::null(), 0)
                };
            }
        }
        for (index, slots) in self.constant_buffers.iter().enumerate() {
            for (&slot, &raw) in slots {
                unsafe {
                    match index {
                        0 => (vtable.VSSetConstantBuffers)(context_raw, slot, 1, &raw),
                        1 => (vtable.PSSetConstantBuffers)(context_raw, slot, 1, &raw),
                        2 => (vtable.CSSetConstantBuffers)(context_raw, slot, 1, &raw),
                        3 => (vtable.GSSetConstantBuffers)(context_raw, slot, 1, &raw),
                        4 => (vtable.HSSetConstantBuffers)(context_raw, slot, 1, &raw),
                        _ => (vtable.DSSetConstantBuffers)(context_raw, slot, 1, &raw),
                    }
                }
            }
        }
        for (index, slots) in self.shader_resources.iter().enumerate() {
            for (&slot, &raw) in slots {
                unsafe {
                    match index {
                        0 => (vtable.VSSetShaderResources)(context_raw, slot, 1, &raw),
                        1 => (vtable.PSSetShaderResources)(context_raw, slot, 1, &raw),
                        2 => (vtable.CSSetShaderResources)(context_raw, slot, 1, &raw),
                        3 => (vtable.GSSetShaderResources)(context_raw, slot, 1, &raw),
                        4 => (vtable.HSSetShaderResources)(context_raw, slot, 1, &raw),
                        _ => (vtable.DSSetShaderResources)(context_raw, slot, 1, &raw),
                    }
                }
            }
        }
        for (index, slots) in self.samplers.iter().enumerate() {
            for (&slot, &raw) in slots {
                unsafe {
                    match index {
                        0 => (vtable.VSSetSamplers)(context_raw, slot, 1, &raw),
                        1 => (vtable.PSSetSamplers)(context_raw, slot, 1, &raw),
                        2 => (vtable.CSSetSamplers)(context_raw, slot, 1, &raw),
                        3 => (vtable.GSSetSamplers)(context_raw, slot, 1, &raw),
                        4 => (vtable.HSSetSamplers)(context_raw, slot, 1, &raw),
                        _ => (vtable.DSSetSamplers)(context_raw, slot, 1, &raw),
                    }
                }
            }
        }
        for (&slot, &raw) in &self.cs_uavs {
            unsafe {
                (vtable.CSSetUnorderedAccessViews)(context_raw, slot, 1, &raw, std::ptr::null());
            }
        }
        if let Some((targets, depth)) = &self.render_targets {
            unsafe {
                (vtable.OMSetRenderTargets)(
                    context_raw,
                    targets.len() as u32,
                    targets.as_ptr(),
                    *depth,
                );
            }
        }
        for (&slot, &raw) in &self.om_uavs {
            unsafe {
                (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                    context_raw,
                    D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    slot,
                    1,
                    &raw,
                    std::ptr::null(),
                );
            }
        }
        if let Some((state, factor, sample_mask)) = &self.blend {
            unsafe {
                (vtable.OMSetBlendState)(context_raw, *state, factor.as_ptr(), *sample_mask);
            }
        }
        if let Some((state, stencil_ref)) = &self.depth_stencil {
            unsafe { (vtable.OMSetDepthStencilState)(context_raw, *state, *stencil_ref) };
        }
        if let Some(state) = self.rasterizer {
            unsafe { (vtable.RSSetState)(context_raw, state) };
        }
        if let Some(viewports) = &self.viewports {
            unsafe {
                (vtable.RSSetViewports)(
                    context_raw,
                    viewports.len() as u32,
                    if viewports.is_empty() {
                        std::ptr::null()
                    } else {
                        viewports.as_ptr()
                    },
                );
            }
        }
        if let Some(scissors) = &self.scissors {
            unsafe {
                (vtable.RSSetScissorRects)(
                    context_raw,
                    scissors.len() as u32,
                    if scissors.is_empty() {
                        std::ptr::null()
                    } else {
                        scissors.as_ptr()
                    },
                );
            }
        }
        if let Some((buffers, offsets)) = &self.stream_output {
            unsafe {
                (vtable.SOSetTargets)(
                    context_raw,
                    buffers.len() as u32,
                    buffers.as_ptr(),
                    offsets.as_ptr(),
                );
            }
        }
        if let Some((predicate, value)) = self.predication {
            unsafe { (vtable.SetPredication)(context_raw, predicate, BOOL::from(value)) };
        }
    }
}

struct RestoreFrame {
    end: usize,
    bound: BoundState,
    context: ContextRestore,
}

unsafe fn set_context_shader(
    context_raw: *mut c_void,
    vtable: &ID3D11DeviceContext_Vtbl,
    stage: md::ShaderStage,
    shader: *mut c_void,
    instances: *const *mut c_void,
    count: u32,
) {
    unsafe {
        match stage {
            md::ShaderStage::Vertex => (vtable.VSSetShader)(context_raw, shader, instances, count),
            md::ShaderStage::Pixel => (vtable.PSSetShader)(context_raw, shader, instances, count),
            md::ShaderStage::Compute => (vtable.CSSetShader)(context_raw, shader, instances, count),
            md::ShaderStage::Geometry => {
                (vtable.GSSetShader)(context_raw, shader, instances, count)
            }
            md::ShaderStage::Hull => (vtable.HSSetShader)(context_raw, shader, instances, count),
            md::ShaderStage::Domain => (vtable.DSSetShader)(context_raw, shader, instances, count),
        }
    }
}

struct OverdrawBatchRestore {
    slot: u32,
    old_uav: Option<ID3D11UnorderedAccessView>,
    original_shader: *mut c_void,
    instance_pointers: Vec<*mut c_void>,
}

pub(super) struct SceneStatistics {
    pub(super) events: Vec<(u32, &'static str)>,
    pub(super) queries: BTreeMap<u32, ID3D11Query>,
}

pub(super) struct SceneHullMirror {
    pub(super) shader: ObjectId,
    pub(super) alternate: ID3D11HullShader,
    pub(super) uav: ID3D11UnorderedAccessView,
    pub(super) slot: u32,
    pub(super) event: usize,
}

pub(super) struct SceneVertexMirror {
    pub(super) shader: ObjectId,
    pub(super) alternate: ID3D11VertexShader,
}

struct SceneProfileEvent {
    start: ID3D11Query,
    end: ID3D11Query,
    counters: Option<(ID3D11Query, ProfileKind)>,
}

struct SceneProfile {
    events: BTreeMap<u32, SceneProfileEvent>,
    disjoint: ID3D11Query,
}

fn create_scene_profile(
    scene: &Scene,
    commands: &[md::Command],
    counters: bool,
) -> Result<Option<SceneProfile>, Error> {
    let mut events = BTreeMap::new();
    for (index, command) in commands.iter().enumerate() {
        let Some(kind) = godray_model::profile::direct3d11_command(command) else {
            continue;
        };
        let start = create_query(&scene.device, D3D11_QUERY_TIMESTAMP, "profile")?;
        let end = create_query(&scene.device, D3D11_QUERY_TIMESTAMP, "profile")?;
        let counters = if counters && matches!(kind, ProfileKind::Draw | ProfileKind::Dispatch) {
            Some((
                create_query(
                    &scene.device,
                    D3D11_QUERY_PIPELINE_STATISTICS,
                    "profile pipeline statistics",
                )?,
                kind,
            ))
        } else {
            None
        };
        events.insert(
            index as u32 + 1,
            SceneProfileEvent {
                start,
                end,
                counters,
            },
        );
    }
    if events.is_empty() {
        return Ok(None);
    }
    let disjoint = create_query(&scene.device, D3D11_QUERY_TIMESTAMP_DISJOINT, "profile")?;
    Ok(Some(SceneProfile { events, disjoint }))
}

fn finish_scene_profile(
    context: &ID3D11DeviceContext,
    profile: Option<SceneProfile>,
) -> Result<Option<Vec<ProfileSample>>, Error> {
    let Some(profile) = profile else {
        return Ok(None);
    };
    let context_raw = Interface::as_raw(context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    unsafe { (vtable.End)(context_raw, Interface::as_raw(&profile.disjoint)) };
    flush_context(context);
    let disjoint: D3D11_QUERY_DATA_TIMESTAMP_DISJOINT =
        wait_query(context, &profile.disjoint, "profile timestamp")?;
    let valid = !disjoint.Disjoint.as_bool() && disjoint.Frequency != 0;
    let mut samples = Vec::with_capacity(profile.events.len());
    for (event, entry) in &profile.events {
        let nanos = if valid {
            let start = wait_query::<u64>(context, &entry.start, "profile timestamp")?;
            let end = wait_query::<u64>(context, &entry.end, "profile timestamp")?;
            Some(end.saturating_sub(start) as f64 * 1_000_000_000.0 / disjoint.Frequency as f64)
        } else {
            None
        };
        let counters = match &entry.counters {
            Some((query, kind)) => {
                let data: D3D11_QUERY_DATA_PIPELINE_STATISTICS =
                    wait_query(context, query, "profile pipeline statistics")?;
                let values = [
                    data.IAVertices,
                    data.IAPrimitives,
                    data.VSInvocations,
                    data.GSInvocations,
                    data.GSPrimitives,
                    data.CInvocations,
                    data.CPrimitives,
                    data.PSInvocations,
                    data.HSInvocations,
                    data.DSInvocations,
                    data.CSInvocations,
                ];
                pipeline_statistics(&values, *kind)
            }
            None => Vec::new(),
        };
        samples.push(ProfileSample {
            event: *event,
            nanos,
            counters,
        });
    }
    Ok(Some(samples))
}

fn create_device(
    capture: &Capture,
    feature_level: u32,
    flags: D3D11_CREATE_DEVICE_FLAG,
) -> Result<(ID3D11Device, ID3D11DeviceContext), Error> {
    let levels = [D3D_FEATURE_LEVEL(feature_level as i32)];
    let captured_adapter = capture.device.as_ref().and_then(|info| {
        let factory =
            unsafe { CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)) }.ok()?;
        let luid = windows::Win32::Foundation::LUID {
            LowPart: info.adapter_luid as u32,
            HighPart: (info.adapter_luid >> 32) as i32,
        };
        unsafe { factory.EnumAdapterByLuid::<IDXGIAdapter>(luid) }.ok()
    });
    let candidates = [
        captured_adapter
            .as_ref()
            .map(|adapter| (Some(adapter), D3D_DRIVER_TYPE_UNKNOWN)),
        Some((None, D3D_DRIVER_TYPE_HARDWARE)),
    ];
    let mut last_error = None;
    for (adapter, driver_type) in candidates.into_iter().flatten() {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut chosen = D3D_FEATURE_LEVEL(0);
        match unsafe {
            D3D11CreateDevice(
                adapter,
                driver_type,
                HMODULE::default(),
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut chosen),
                Some(&mut context),
            )
        } {
            Ok(()) => {
                if let (Some(device), Some(context)) = (device, context) {
                    return Ok((device, context));
                }
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(windows_error(match last_error {
        Some(error) => format!("Direct3D 11 device creation failed: {error}"),
        None => "Direct3D 11 created no device".to_owned(),
    }))
}

pub(super) struct Scene {
    pub(super) device: ID3D11Device,
    pub(super) context: ID3D11DeviceContext,
    device3: Option<ID3D11Device3>,
    standard_swizzle: bool,
    warnings: Vec<String>,
    capabilities: Vec<CapabilityDiagnostic>,
    resources: BTreeMap<ObjectId, (md::ResourceDesc, ResourceHandle)>,
    tile_pool_sizes: BTreeMap<ObjectId, u64>,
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
    video_device: Option<ID3D11VideoDevice>,
    video_decoders: BTreeMap<ObjectId, ID3D11VideoDecoder>,
    video_enumerators: BTreeMap<ObjectId, ID3D11VideoProcessorEnumerator>,
    video_processors: BTreeMap<ObjectId, ID3D11VideoProcessor>,
    video_decoder_views: BTreeMap<ObjectId, ID3D11VideoDecoderOutputView>,
    video_input_views: BTreeMap<ObjectId, ID3D11VideoProcessorInputView>,
    video_output_views: BTreeMap<ObjectId, ID3D11VideoProcessorOutputView>,
    video_crypto_sessions: BTreeMap<ObjectId, ID3D11CryptoSession>,
    video_authenticated_channels: BTreeMap<ObjectId, ID3D11AuthenticatedChannel>,
    decoder_buffers: BTreeMap<(u32, i32), (*mut c_void, u32)>,
    info_queue: Option<ID3D11InfoQueue>,
    bound: BoundState,
    override_rasterizer: Option<StateHandle>,
    override_depth_stencil: Option<StateHandle>,
    override_blend: Option<StateHandle>,
    state_override: godray_model::StateOverride,
    variant_states: Vec<StateHandle>,
    pub(super) probe: Option<SceneProbe>,
    pub(super) overdraw_batch: Option<SceneOverdrawBatch>,
    pub(super) access_batch: Option<SceneAccessBatch>,
    history_batch: Option<SceneHistoryBatch>,
    history_executing: bool,
    pub(super) hull_mirror: Option<SceneHullMirror>,
    pub(super) vertex_mirror: Option<SceneVertexMirror>,
    pub(super) statistics: Option<SceneStatistics>,
    profile: Option<SceneProfile>,
    _device_lease: Option<D3d11DeviceLease>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct D3d11DeviceKey {
    feature_level: u32,
    validate: bool,
    adapter_luid: Option<u64>,
}

struct SendD3d11Device {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}

unsafe impl Send for SendD3d11Device {}

struct D3d11DevicePool {
    devices: Mutex<HashMap<D3d11DeviceKey, Vec<SendD3d11Device>>>,
}

const D3D11_POOL_LIMIT_PER_KEY: usize = 8;
const D3D11_POOL_KEY_LIMIT: usize = 32;

fn d3d11_device_pool() -> &'static D3d11DevicePool {
    static POOL: OnceLock<D3d11DevicePool> = OnceLock::new();
    POOL.get_or_init(|| D3d11DevicePool {
        devices: Mutex::new(HashMap::new()),
    })
}

fn take_d3d11_device(key: &D3d11DeviceKey) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    d3d11_device_pool()
        .devices
        .lock()
        .expect("Direct3D 11 replay device pool lock poisoned")
        .get_mut(key)
        .and_then(Vec::pop)
        .map(|entry| (entry.device, entry.context))
}

struct D3d11DeviceLease {
    key: D3d11DeviceKey,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}

impl Drop for D3d11DeviceLease {
    fn drop(&mut self) {
        let mut pool = d3d11_device_pool()
            .devices
            .lock()
            .expect("Direct3D 11 replay device pool lock poisoned");
        if pool.len() >= D3D11_POOL_KEY_LIMIT && !pool.contains_key(&self.key) {
            pool.clear();
        }
        let devices = pool.entry(self.key.clone()).or_default();
        if devices.len() < D3D11_POOL_LIMIT_PER_KEY {
            devices.push(SendD3d11Device {
                device: self.device.clone(),
                context: self.context.clone(),
            });
        }
    }
}

impl Scene {
    pub(super) fn new(capture: &Capture, validate: bool) -> Result<Self, Error> {
        Self::build(capture, validate, None)
    }

    pub(super) fn new_instrumented(capture: &Capture, validate: bool) -> Result<Self, Error> {
        Self::build(capture, validate, Some(0xb000))
    }

    fn build(
        capture: &Capture,
        validate: bool,
        minimum_feature_level: Option<u32>,
    ) -> Result<Self, Error> {
        let feature_level = capture
            .device
            .as_ref()
            .map(|device| device.feature_level)
            .or_else(|| capture.info.as_ref().map(|info| info.feature_level))
            .unwrap_or(0xb000);
        let flags = if validate {
            D3D11_CREATE_DEVICE_DEBUG
        } else {
            D3D11_CREATE_DEVICE_FLAG(0)
        };
        let preferred =
            minimum_feature_level.map_or(feature_level, |minimum| feature_level.max(minimum));
        let key = D3d11DeviceKey {
            feature_level: preferred,
            validate,
            adapter_luid: capture.device.as_ref().map(|device| device.adapter_luid),
        };
        let (device, context, lease) = if let Some((device, context)) = take_d3d11_device(&key) {
            unsafe { context.ClearState() };
            let lease = D3d11DeviceLease {
                key,
                device: device.clone(),
                context: context.clone(),
            };
            (device, context, Some(lease))
        } else {
            let (device, context) = match create_device(capture, preferred, flags) {
                Ok(pair) => pair,
                Err(error) if preferred == feature_level => return Err(error),
                Err(_) => create_device(capture, feature_level, flags)?,
            };
            let lease = D3d11DeviceLease {
                key,
                device: device.clone(),
                context: context.clone(),
            };
            (device, context, Some(lease))
        };
        let info_queue = if validate {
            let queue = device.cast::<ID3D11InfoQueue>().map_err(|error| {
                windows_error(format!("Direct3D 11 info queue is unavailable: {error}"))
            })?;
            unsafe { queue.ClearStoredMessages() };
            Some(queue)
        } else {
            None
        };
        let device3 = device.cast::<ID3D11Device3>().ok();
        let standard_swizzle = {
            let mut options = D3D11_FEATURE_DATA_D3D11_OPTIONS2::default();
            device3.is_some()
                && unsafe {
                    device.CheckFeatureSupport(
                        D3D11_FEATURE_D3D11_OPTIONS2,
                        (&raw mut options).cast(),
                        std::mem::size_of::<D3D11_FEATURE_DATA_D3D11_OPTIONS2>() as u32,
                    )
                }
                .is_ok()
                && options.StandardSwizzle.as_bool()
        };
        let video_device = device.cast::<ID3D11VideoDevice>().ok();
        let mut scene = Self {
            device,
            context,
            device3,
            standard_swizzle,
            warnings: Vec::new(),
            capabilities: Vec::new(),
            resources: BTreeMap::new(),
            tile_pool_sizes: BTreeMap::new(),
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
            video_device,
            video_decoders: BTreeMap::new(),
            video_enumerators: BTreeMap::new(),
            video_processors: BTreeMap::new(),
            video_decoder_views: BTreeMap::new(),
            video_input_views: BTreeMap::new(),
            video_output_views: BTreeMap::new(),
            video_crypto_sessions: BTreeMap::new(),
            video_authenticated_channels: BTreeMap::new(),
            decoder_buffers: BTreeMap::new(),
            info_queue,
            bound: BoundState::default(),
            override_rasterizer: None,
            override_depth_stencil: None,
            override_blend: None,
            state_override: godray_model::StateOverride::default(),
            variant_states: Vec::new(),
            probe: None,
            overdraw_batch: None,
            access_batch: None,
            history_batch: None,
            history_executing: false,
            hull_mirror: None,
            vertex_mirror: None,
            statistics: None,
            profile: None,
            _device_lease: lease,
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
        scene.create_video(capture)?;
        Ok(scene)
    }

    fn create_resources(&mut self, capture: &Capture) -> Result<(), Error> {
        let mut warnings = Vec::new();
        let mut capabilities = Vec::new();
        for (&id, entry) in &capture.resources {
            let replay_desc = replay_resource_desc(
                capture,
                id,
                &entry.resource,
                self.standard_swizzle,
                self.device3.is_some(),
                &mut warnings,
                &mut capabilities,
            );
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
                    let initial_pointer = if subresources.is_empty() {
                        None
                    } else {
                        Some(subresources.as_ptr())
                    };
                    let create_result = if desc.layout != md::TEXTURE_LAYOUT_UNDEFINED {
                        let device3 = self.device3.as_ref().ok_or_else(|| {
                            windows_error(format!(
                                "Direct3D 11 texture {} requires ID3D11Device3 to recreate layout {}",
                                id.raw(),
                                desc.layout
                            ))
                        })?;
                        let mut windows_desc1 = translate::texture2d_desc_to_windows1(desc);
                        if desc.sample_count > 1 {
                            msaa::adjust_creation_desc1(&mut windows_desc1);
                        }
                        let mut texture1: Option<ID3D11Texture2D1> = None;
                        let result = unsafe {
                            device3.CreateTexture2D1(
                                &windows_desc1,
                                initial_pointer,
                                Some(&mut texture1),
                            )
                        };
                        match result {
                            Ok(()) => {
                                let created = texture1.ok_or_else(|| {
                                    windows_error(format!(
                                        "Direct3D 11 CreateTexture2D1 returned no resource {}",
                                        id.raw()
                                    ))
                                })?;
                                texture = Some(created.cast::<ID3D11Texture2D>().map_err(
                                    |error| {
                                        windows_error(format!(
                                            "Direct3D 11 CreateTexture2D1 resource {} has no base interface: {error}",
                                            id.raw()
                                        ))
                                    },
                                )?);
                                Ok(())
                            }
                            Err(error) => Err(error),
                        }
                    } else {
                        unsafe {
                            self.device.CreateTexture2D(
                                &windows_desc,
                                initial_pointer,
                                Some(&mut texture),
                            )
                        }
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
                    let initial_pointer = if subresources.is_empty() {
                        None
                    } else {
                        Some(subresources.as_ptr())
                    };
                    if desc.layout != md::TEXTURE_LAYOUT_UNDEFINED {
                        let device3 = self.device3.as_ref().ok_or_else(|| {
                            windows_error(format!(
                                "Direct3D 11 texture3d {} requires ID3D11Device3 to recreate layout {}",
                                id.raw(),
                                desc.layout
                            ))
                        })?;
                        let windows_desc1 = translate::texture3d_desc_to_windows1(desc);
                        let mut texture1: Option<ID3D11Texture3D1> = None;
                        unsafe {
                            device3
                                .CreateTexture3D1(
                                    &windows_desc1,
                                    initial_pointer,
                                    Some(&mut texture1),
                                )
                                .map_err(|error| {
                                    windows_error(format!(
                                        "Direct3D 11 CreateTexture3D1 for resource {} failed: {error}",
                                        id.raw()
                                    ))
                                })?;
                        }
                        let created = texture1.ok_or_else(|| {
                            windows_error(format!(
                                "Direct3D 11 CreateTexture3D1 returned no resource {}",
                                id.raw()
                            ))
                        })?;
                        texture = Some(created.cast::<ID3D11Texture3D>().map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 CreateTexture3D1 resource {} has no base interface: {error}",
                                id.raw()
                            ))
                        })?);
                    } else {
                        unsafe {
                            self.device
                                .CreateTexture3D(
                                    &windows_desc,
                                    initial_pointer,
                                    Some(&mut texture),
                                )
                                .map_err(|error| {
                                    windows_error(format!(
                                        "Direct3D 11 CreateTexture3D for resource {} failed: {error}",
                                        id.raw()
                                    ))
                                })?;
                        }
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
            if let md::ResourceKind::Buffer(buffer) = &entry.resource.kind
                && buffer.misc_flags & D3D11_RESOURCE_MISC_TILE_POOL.0 as u32 != 0
            {
                self.tile_pool_sizes
                    .insert(id, u64::from(buffer.byte_width));
            }
        }
        self.warnings.extend(warnings);
        capabilities.sort();
        capabilities.dedup();
        self.capabilities = capabilities;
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

    pub(super) fn class_linkage(&self, id: ObjectId) -> Result<ID3D11ClassLinkage, Error> {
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
            let bytecode =
                godray_shader::dxbc::message::sanitize(&shader.bytecode).map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 shader {} message stripping failed: {error}",
                        id.raw()
                    ))
                })?;
            let handle = match shader.stage {
                md::ShaderStage::Vertex => {
                    let mut out: Option<ID3D11VertexShader> = None;
                    unsafe {
                        self.device
                            .CreateVertexShader(&bytecode, linkage.as_ref(), Some(&mut out))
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
                                    &bytecode,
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
                                    &bytecode,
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
                            .CreateHullShader(&bytecode, linkage.as_ref(), Some(&mut out))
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
                            .CreateDomainShader(&bytecode, linkage.as_ref(), Some(&mut out))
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
                            .CreatePixelShader(&bytecode, linkage.as_ref(), Some(&mut out))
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
                            .CreateComputeShader(&bytecode, linkage.as_ref(), Some(&mut out))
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
            let layout_bytecode = godray_shader::dxbc::message::sanitize(&layout.shader_bytecode)
                .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 input layout {} message stripping failed: {error}",
                    id.raw()
                ))
            })?;
            unsafe {
                self.device
                    .CreateInputLayout(&elements, &layout_bytecode, Some(&mut out))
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

    fn apply_state_override(
        &mut self,
        capture: &Capture,
        state: &godray_model::StateOverride,
    ) -> Result<(), Error> {
        if state.is_empty() {
            return Ok(());
        }
        self.state_override = state.clone();
        for (&id, model) in &capture.states {
            let mut patched = model.clone();
            patched.apply_state_override(state);
            if &patched == model {
                continue;
            }
            let handle = create_state_handle(&self.device, &patched).map_err(|message| {
                windows_error(format!(
                    "Direct3D 11 overridden state {}: {message}",
                    id.raw()
                ))
            })?;
            self.states.insert(id, handle);
        }
        if state.has_rasterizer_override() {
            let mut desc = md::RasterizerDesc::default();
            desc.apply_state_override(state);
            self.override_rasterizer = Some(
                create_state_handle(&self.device, &md::StateObject::Rasterizer(desc)).map_err(
                    |message| {
                        windows_error(format!(
                            "Direct3D 11 overridden default rasterizer state: {message}"
                        ))
                    },
                )?,
            );
        }
        if state.has_depth_override() {
            let mut desc = md::DepthStencilDesc::default();
            desc.apply_state_override(state);
            self.override_depth_stencil = Some(
                create_state_handle(&self.device, &md::StateObject::DepthStencil(desc)).map_err(
                    |message| {
                        windows_error(format!(
                            "Direct3D 11 overridden default depth stencil state: {message}"
                        ))
                    },
                )?,
            );
        }
        if state.has_blend_override() {
            let mut desc = md::BlendDesc::default();
            desc.apply_state_override(state);
            self.override_blend = Some(
                create_state_handle(&self.device, &md::StateObject::Blend(Box::new(desc)))
                    .map_err(|message| {
                        windows_error(format!(
                            "Direct3D 11 overridden default blend state: {message}"
                        ))
                    })?,
            );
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

    pub(super) fn resource_raw(&self, id: ObjectId) -> Result<*mut std::ffi::c_void, Error> {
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

    fn resource_buffer(&self, id: ObjectId) -> Result<&ID3D11Buffer, Error> {
        match self.resources.get(&id) {
            Some((_, ResourceHandle::Buffer(buffer))) => Ok(buffer),
            _ => Err(windows_error(format!(
                "Direct3D 11 buffer {} is missing in replay",
                id.raw()
            ))),
        }
    }

    fn resource_texture2d(&self, id: ObjectId) -> Result<&ID3D11Texture2D, Error> {
        match self.resources.get(&id) {
            Some((_, ResourceHandle::Texture2D(texture))) => Ok(texture),
            _ => Err(windows_error(format!(
                "Direct3D 11 texture2d {} is missing in replay",
                id.raw()
            ))),
        }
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

    fn apply_tile_pool_resize(&mut self, tile_pool: ObjectId, new_size: u64) -> Result<(), Error> {
        let context2 = self
            .context
            .cast::<ID3D11DeviceContext2>()
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 resize tile pool requires ID3D11DeviceContext2: {error}"
                ))
            })?;
        let raw = Interface::as_raw(&context2);
        let vtable = unsafe { &**(raw as *const *const ID3D11DeviceContext2_Vtbl) };
        let pool = self.resource_raw(tile_pool)?;
        let result = unsafe { (vtable.ResizeTilePool)(raw, pool, new_size) };
        if result.0 < 0 {
            return Err(windows_error(format!(
                "Direct3D 11 ResizeTilePool for tile pool {} failed with 0x{:08x}",
                tile_pool.raw(),
                result.0
            )));
        }
        self.tile_pool_sizes.insert(tile_pool, new_size);
        Ok(())
    }

    pub(super) fn apply_initial_tile_mappings(
        &mut self,
        capture: &Capture,
        frame: u32,
    ) -> Result<(), Error> {
        for (record_frame, operation) in &capture.tile_operations {
            if *record_frame >= frame {
                continue;
            }
            match operation {
                md::TileOperation::Update(update) => self.apply_tile_update(update)?,
                md::TileOperation::Copy(copy) => self.apply_tile_copy(copy)?,
                md::TileOperation::Resize {
                    tile_pool,
                    new_size,
                } => self.apply_tile_pool_resize(*tile_pool, *new_size)?,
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

    fn create_video(&mut self, capture: &Capture) -> Result<(), Error> {
        if capture.video_objects.is_empty() {
            return Ok(());
        }
        let device = self.video_device.clone().ok_or_else(|| {
            windows_error("Direct3D 11 video replay requires ID3D11VideoDevice support")
        })?;
        for (&id, object) in &capture.video_objects {
            match object {
                md::VideoObject::ProcessorEnumerator(desc) => {
                    let windows_desc = translate::video_processor_content_desc_to_windows(desc);
                    let created = unsafe { device.CreateVideoProcessorEnumerator(&windows_desc) }
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 CreateVideoProcessorEnumerator for video object {} failed: {error}",
                                id.raw()
                            ))
                        })?;
                    self.video_enumerators.insert(id, created);
                }
                md::VideoObject::Decoder { desc, config } => {
                    let windows_desc = translate::video_decoder_desc_to_windows(desc);
                    let windows_config = translate::video_decoder_config_to_windows(config);
                    let created = unsafe {
                        device.CreateVideoDecoder(&windows_desc, &windows_config)
                    }
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CreateVideoDecoder for video object {} failed: {error}",
                            id.raw()
                        ))
                    })?;
                    self.video_decoders.insert(id, created);
                }
                md::VideoObject::AuthenticatedChannel { channel_type } => {
                    let created = unsafe {
                        device.CreateAuthenticatedChannel(D3D11_AUTHENTICATED_CHANNEL_TYPE(
                            *channel_type,
                        ))
                    }
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CreateAuthenticatedChannel for video object {} failed: {error}",
                            id.raw()
                        ))
                    })?;
                    self.video_authenticated_channels.insert(id, created);
                }
                md::VideoObject::CryptoSession {
                    crypto_type,
                    decoder_profile,
                    key_exchange_type,
                } => {
                    let crypto = translate::guid_from_model(*crypto_type);
                    let profile = decoder_profile.map(translate::guid_from_model);
                    let exchange = translate::guid_from_model(*key_exchange_type);
                    let created = unsafe {
                        device.CreateCryptoSession(
                            &crypto,
                            profile.as_ref().map(|value| value as *const _),
                            &exchange,
                        )
                    }
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CreateCryptoSession for video object {} failed: {error}",
                            id.raw()
                        ))
                    })?;
                    self.video_crypto_sessions.insert(id, created);
                }
                md::VideoObject::Processor { .. }
                | md::VideoObject::DecoderOutputView { .. }
                | md::VideoObject::ProcessorInputView { .. }
                | md::VideoObject::ProcessorOutputView { .. } => {}
            }
        }
        for (&id, object) in &capture.video_objects {
            match object {
                md::VideoObject::Processor {
                    enumerator,
                    rate_conversion_index,
                } => {
                    let enumerator = self.video_enumerator(*enumerator)?;
                    let created = unsafe {
                        device.CreateVideoProcessor(enumerator, *rate_conversion_index)
                    }
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CreateVideoProcessor for video object {} failed: {error}",
                            id.raw()
                        ))
                    })?;
                    self.video_processors.insert(id, created);
                }
                md::VideoObject::DecoderOutputView { resource, desc } => {
                    let raw = self.resource_raw(*resource)?;
                    let resource = ManuallyDrop::new(unsafe { ID3D11Resource::from_raw(raw) });
                    let windows_desc = translate::video_decoder_output_view_to_windows(desc);
                    let mut out: Option<ID3D11VideoDecoderOutputView> = None;
                    unsafe {
                        device.CreateVideoDecoderOutputView(
                            &*resource,
                            &windows_desc,
                            Some(&mut out),
                        )
                    }
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CreateVideoDecoderOutputView for video object {} failed: {error}",
                            id.raw()
                        ))
                    })?;
                    let view = out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no video decoder output view {}",
                            id.raw()
                        ))
                    })?;
                    self.video_decoder_views.insert(id, view);
                }
                md::VideoObject::ProcessorInputView {
                    resource,
                    enumerator,
                    desc,
                } => {
                    let raw = self.resource_raw(*resource)?;
                    let resource = ManuallyDrop::new(unsafe { ID3D11Resource::from_raw(raw) });
                    let enumerator = self.video_enumerator(*enumerator)?;
                    let windows_desc = translate::video_processor_input_view_to_windows(desc);
                    let mut out: Option<ID3D11VideoProcessorInputView> = None;
                    unsafe {
                        device.CreateVideoProcessorInputView(
                            &*resource,
                            enumerator,
                            &windows_desc,
                            Some(&mut out),
                        )
                    }
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CreateVideoProcessorInputView for video object {} failed: {error}",
                            id.raw()
                        ))
                    })?;
                    let view = out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no video processor input view {}",
                            id.raw()
                        ))
                    })?;
                    self.video_input_views.insert(id, view);
                }
                md::VideoObject::ProcessorOutputView {
                    resource,
                    enumerator,
                    desc,
                } => {
                    let raw = self.resource_raw(*resource)?;
                    let resource = ManuallyDrop::new(unsafe { ID3D11Resource::from_raw(raw) });
                    let enumerator = self.video_enumerator(*enumerator)?;
                    let windows_desc = translate::video_processor_output_view_to_windows(desc);
                    let mut out: Option<ID3D11VideoProcessorOutputView> = None;
                    unsafe {
                        device.CreateVideoProcessorOutputView(
                            &*resource,
                            enumerator,
                            &windows_desc,
                            Some(&mut out),
                        )
                    }
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 CreateVideoProcessorOutputView for video object {} failed: {error}",
                            id.raw()
                        ))
                    })?;
                    let view = out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no video processor output view {}",
                            id.raw()
                        ))
                    })?;
                    self.video_output_views.insert(id, view);
                }
                md::VideoObject::ProcessorEnumerator(_)
                | md::VideoObject::Decoder { .. }
                | md::VideoObject::CryptoSession { .. }
                | md::VideoObject::AuthenticatedChannel { .. } => {}
            }
        }
        Ok(())
    }

    fn video_enumerator(&self, id: ObjectId) -> Result<&ID3D11VideoProcessorEnumerator, Error> {
        self.video_enumerators.get(&id).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 video processor enumerator {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn video_decoder(&self, id: ObjectId) -> Result<&ID3D11VideoDecoder, Error> {
        self.video_decoders.get(&id).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 video decoder {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn video_processor(&self, id: ObjectId) -> Result<&ID3D11VideoProcessor, Error> {
        self.video_processors.get(&id).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 video processor {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn video_decoder_view(&self, id: ObjectId) -> Result<&ID3D11VideoDecoderOutputView, Error> {
        self.video_decoder_views.get(&id).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 video decoder output view {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn video_input_view(&self, id: ObjectId) -> Result<&ID3D11VideoProcessorInputView, Error> {
        self.video_input_views.get(&id).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 video processor input view {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn video_output_view(&self, id: ObjectId) -> Result<&ID3D11VideoProcessorOutputView, Error> {
        self.video_output_views.get(&id).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 video processor output view {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn video_crypto_session(&self, id: ObjectId) -> Result<&ID3D11CryptoSession, Error> {
        self.video_crypto_sessions.get(&id).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 video crypto session {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn video_authenticated_channel(
        &self,
        id: ObjectId,
    ) -> Result<&ID3D11AuthenticatedChannel, Error> {
        self.video_authenticated_channels.get(&id).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 video authenticated channel {} is missing in replay",
                id.raw()
            ))
        })
    }

    fn apply_video_command(
        &mut self,
        context: &ID3D11DeviceContext,
        command: &md::Command,
    ) -> Result<(), Error> {
        let video = context.cast::<ID3D11VideoContext>().map_err(|error| {
            windows_error(format!(
                "Direct3D 11 video command requires ID3D11VideoContext: {error}"
            ))
        })?;
        match command {
            md::Command::VideoDecoderBeginFrame {
                decoder,
                output_view,
                content_key,
            } => {
                let decoder_id = decoder.raw();
                let decoder = self.video_decoder(*decoder)?.clone();
                self.decoder_buffers.retain(|(id, _), _| *id != decoder_id);
                let view = self.video_decoder_view(*output_view)?.clone();
                let key_pointer = if content_key.is_empty() {
                    None
                } else {
                    Some(content_key.as_ptr().cast::<c_void>())
                };
                unsafe {
                    video
                        .DecoderBeginFrame(&decoder, &view, content_key.len() as u32, key_pointer)
                        .map_err(|error| {
                            windows_error(format!("Direct3D 11 DecoderBeginFrame failed: {error}"))
                        })?;
                }
            }
            md::Command::VideoDecoderGetBuffer {
                decoder,
                buffer_type,
            } => {
                let decoder_id = decoder.raw();
                let decoder = self.video_decoder(*decoder)?.clone();
                let mut size = 0u32;
                let mut pointer = std::ptr::null_mut();
                unsafe {
                    video
                        .GetDecoderBuffer(
                            &decoder,
                            D3D11_VIDEO_DECODER_BUFFER_TYPE(*buffer_type),
                            &mut size,
                            &mut pointer,
                        )
                        .map_err(|error| {
                            windows_error(format!("Direct3D 11 GetDecoderBuffer failed: {error}"))
                        })?;
                }
                self.decoder_buffers
                    .insert((decoder_id, *buffer_type), (pointer, size));
            }
            md::Command::VideoDecoderReleaseBuffer {
                decoder,
                buffer_type,
            } => {
                let decoder = self.video_decoder(*decoder)?.clone();
                unsafe {
                    video
                        .ReleaseDecoderBuffer(
                            &decoder,
                            D3D11_VIDEO_DECODER_BUFFER_TYPE(*buffer_type),
                        )
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 ReleaseDecoderBuffer failed: {error}"
                            ))
                        })?;
                }
            }
            md::Command::VideoDecoderSubmitBuffers { decoder, buffers } => {
                let decoder_id = decoder.raw();
                let decoder = self.video_decoder(*decoder)?.clone();
                let mut ivs: Vec<Vec<u8>> = buffers
                    .iter()
                    .map(|buffer| buffer.desc.iv.clone())
                    .collect();
                let mut descriptors = Vec::with_capacity(buffers.len());
                for (buffer, iv) in buffers.iter().zip(ivs.iter_mut()) {
                    let Some((pointer, size)) = self
                        .decoder_buffers
                        .get(&(decoder_id, buffer.desc.buffer_type))
                        .copied()
                    else {
                        return Err(windows_error(
                            "Direct3D 11 SubmitDecoderBuffers used a buffer that replay has not acquired",
                        ));
                    };
                    if buffer.contents.len() > size as usize {
                        return Err(windows_error(format!(
                            "Direct3D 11 decoder buffer carries {} bytes, but hardware buffer holds {size}",
                            buffer.contents.len()
                        )));
                    }
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            buffer.contents.as_ptr(),
                            pointer.cast::<u8>(),
                            buffer.contents.len(),
                        );
                    }
                    descriptors.push(D3D11_VIDEO_DECODER_BUFFER_DESC {
                        BufferType: D3D11_VIDEO_DECODER_BUFFER_TYPE(buffer.desc.buffer_type),
                        BufferIndex: buffer.desc.buffer_index,
                        DataOffset: buffer.desc.data_offset,
                        DataSize: buffer.desc.data_size,
                        FirstMBaddress: buffer.desc.first_mb_address,
                        NumMBsInBuffer: buffer.desc.mbs_in_buffer,
                        Width: buffer.desc.width,
                        Height: buffer.desc.height,
                        Stride: buffer.desc.stride,
                        ReservedBits: buffer.desc.reserved_bits,
                        pIV: if iv.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            iv.as_mut_ptr().cast::<c_void>()
                        },
                        IVSize: iv.len() as u32,
                        PartialEncryption: BOOL::from(buffer.desc.partial_encryption),
                        EncryptedBlockInfo: D3D11_ENCRYPTED_BLOCK_INFO {
                            NumEncryptedBytesAtBeginning: buffer
                                .desc
                                .encrypted_block_info
                                .encrypted_bytes_at_beginning,
                            NumBytesInSkipPattern: buffer
                                .desc
                                .encrypted_block_info
                                .bytes_in_skip_pattern,
                            NumBytesInEncryptPattern: buffer
                                .desc
                                .encrypted_block_info
                                .bytes_in_encrypt_pattern,
                        },
                    });
                }
                unsafe {
                    video
                        .SubmitDecoderBuffers(&decoder, &descriptors)
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 SubmitDecoderBuffers failed: {error}"
                            ))
                        })?;
                }
            }
            md::Command::VideoDecoderEndFrame { decoder } => {
                let decoder = self.video_decoder(*decoder)?.clone();
                unsafe {
                    video.DecoderEndFrame(&decoder).map_err(|error| {
                        windows_error(format!("Direct3D 11 DecoderEndFrame failed: {error}"))
                    })?;
                }
            }
            md::Command::VideoProcessorSetOutputTargetRect {
                processor,
                enable,
                rect,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let windows_rect = rect.map(translate::rect_to_windows);
                unsafe {
                    video.VideoProcessorSetOutputTargetRect(
                        &processor,
                        *enable,
                        windows_rect.as_ref().map(|value| value as *const _),
                    );
                }
            }
            md::Command::VideoProcessorSetOutputBackgroundColor {
                processor,
                ycbcr,
                color,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let color = translate::video_color_to_windows(*color, *ycbcr);
                unsafe {
                    video.VideoProcessorSetOutputBackgroundColor(&processor, *ycbcr, &color);
                }
            }
            md::Command::VideoProcessorSetOutputColorSpace {
                processor,
                color_space,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let space = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: *color_space,
                };
                unsafe { video.VideoProcessorSetOutputColorSpace(&processor, &space) };
            }
            md::Command::VideoProcessorSetOutputAlphaFillMode {
                processor,
                mode,
                stream_index,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                unsafe {
                    video.VideoProcessorSetOutputAlphaFillMode(
                        &processor,
                        D3D11_VIDEO_PROCESSOR_ALPHA_FILL_MODE(*mode),
                        *stream_index,
                    );
                }
            }
            md::Command::VideoProcessorSetOutputConstriction {
                processor,
                enable,
                size,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                unsafe {
                    video.VideoProcessorSetOutputConstriction(
                        &processor,
                        *enable,
                        windows::Win32::Foundation::SIZE {
                            cx: size.width,
                            cy: size.height,
                        },
                    );
                }
            }
            md::Command::VideoProcessorSetOutputStereoMode { processor, enable } => {
                let processor = self.video_processor(*processor)?.clone();
                unsafe {
                    video.VideoProcessorSetOutputStereoMode(&processor, *enable);
                }
            }
            md::Command::VideoProcessorSetStreamFrameFormat {
                processor,
                stream,
                format,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                unsafe {
                    video.VideoProcessorSetStreamFrameFormat(
                        &processor,
                        *stream,
                        D3D11_VIDEO_FRAME_FORMAT(*format),
                    );
                }
            }
            md::Command::VideoProcessorSetStreamColorSpace {
                processor,
                stream,
                color_space,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let space = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: *color_space,
                };
                unsafe {
                    video.VideoProcessorSetStreamColorSpace(&processor, *stream, &space);
                }
            }
            md::Command::VideoProcessorSetStreamOutputRate {
                processor,
                stream,
                output_rate,
                repeat_frame,
                custom_rate,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let rate = custom_rate.map(|value| {
                    windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL {
                        Numerator: value.numerator,
                        Denominator: value.denominator,
                    }
                });
                unsafe {
                    video.VideoProcessorSetStreamOutputRate(
                        &processor,
                        *stream,
                        D3D11_VIDEO_PROCESSOR_OUTPUT_RATE(*output_rate),
                        *repeat_frame,
                        rate.as_ref().map(|value| value as *const _),
                    );
                }
            }
            md::Command::VideoProcessorSetStreamSourceRect {
                processor,
                stream,
                enable,
                rect,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let windows_rect = rect.map(translate::rect_to_windows);
                unsafe {
                    video.VideoProcessorSetStreamSourceRect(
                        &processor,
                        *stream,
                        *enable,
                        windows_rect.as_ref().map(|value| value as *const _),
                    );
                }
            }
            md::Command::VideoProcessorSetStreamDestRect {
                processor,
                stream,
                enable,
                rect,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let windows_rect = rect.map(translate::rect_to_windows);
                unsafe {
                    video.VideoProcessorSetStreamDestRect(
                        &processor,
                        *stream,
                        *enable,
                        windows_rect.as_ref().map(|value| value as *const _),
                    );
                }
            }
            md::Command::VideoProcessorSetStreamAlpha {
                processor,
                stream,
                enable,
                alpha,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                unsafe {
                    video.VideoProcessorSetStreamAlpha(&processor, *stream, *enable, *alpha);
                }
            }
            md::Command::VideoProcessorSetStreamPalette {
                processor,
                stream,
                entries,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let entries = if entries.is_empty() {
                    None
                } else {
                    Some(entries.as_slice())
                };
                unsafe {
                    video.VideoProcessorSetStreamPalette(&processor, *stream, entries);
                }
            }
            md::Command::VideoProcessorSetStreamPixelAspectRatio {
                processor,
                stream,
                enable,
                source_rate,
                destination_rate,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let source = source_rate.map(|value| {
                    windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL {
                        Numerator: value.numerator,
                        Denominator: value.denominator,
                    }
                });
                let destination = destination_rate.map(|value| {
                    windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL {
                        Numerator: value.numerator,
                        Denominator: value.denominator,
                    }
                });
                unsafe {
                    video.VideoProcessorSetStreamPixelAspectRatio(
                        &processor,
                        *stream,
                        *enable,
                        source.as_ref().map(|value| value as *const _),
                        destination.as_ref().map(|value| value as *const _),
                    );
                }
            }
            md::Command::VideoProcessorSetStreamLumaKey {
                processor,
                stream,
                enable,
                lower,
                upper,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                unsafe {
                    video.VideoProcessorSetStreamLumaKey(
                        &processor, *stream, *enable, *lower, *upper,
                    );
                }
            }
            md::Command::VideoProcessorSetStreamStereoFormat {
                processor,
                stream,
                enable,
                format,
                left_view_frame0,
                base_view_frame0,
                flip_mode,
                mono_offset,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                unsafe {
                    video.VideoProcessorSetStreamStereoFormat(
                        &processor,
                        *stream,
                        *enable,
                        D3D11_VIDEO_PROCESSOR_STEREO_FORMAT(*format),
                        *left_view_frame0,
                        *base_view_frame0,
                        D3D11_VIDEO_PROCESSOR_STEREO_FLIP_MODE(*flip_mode),
                        *mono_offset,
                    );
                }
            }
            md::Command::VideoProcessorSetStreamAutoProcessingMode {
                processor,
                stream,
                enable,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                unsafe {
                    video.VideoProcessorSetStreamAutoProcessingMode(&processor, *stream, *enable);
                }
            }
            md::Command::VideoProcessorSetStreamFilter {
                processor,
                stream,
                filter,
                enable,
                level,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                unsafe {
                    video.VideoProcessorSetStreamFilter(
                        &processor,
                        *stream,
                        D3D11_VIDEO_PROCESSOR_FILTER(*filter),
                        *enable,
                        *level,
                    );
                }
            }
            md::Command::VideoProcessorSetOutputColorSpace1 {
                processor,
                color_space,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let video1 = video.cast::<ID3D11VideoContext1>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 VideoProcessorSetOutputColorSpace1 requires ID3D11VideoContext1: {error}"
                    ))
                })?;
                unsafe {
                    video1.VideoProcessorSetOutputColorSpace1(
                        &processor,
                        windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(*color_space),
                    );
                }
            }
            md::Command::VideoProcessorSetOutputShaderUsage {
                processor,
                shader_usage,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let video1 = video.cast::<ID3D11VideoContext1>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 VideoProcessorSetOutputShaderUsage requires ID3D11VideoContext1: {error}"
                    ))
                })?;
                unsafe {
                    video1.VideoProcessorSetOutputShaderUsage(&processor, *shader_usage);
                }
            }
            md::Command::VideoProcessorSetStreamColorSpace1 {
                processor,
                stream,
                color_space,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let video1 = video.cast::<ID3D11VideoContext1>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 VideoProcessorSetStreamColorSpace1 requires ID3D11VideoContext1: {error}"
                    ))
                })?;
                unsafe {
                    video1.VideoProcessorSetStreamColorSpace1(
                        &processor,
                        *stream,
                        windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(*color_space),
                    );
                }
            }
            md::Command::VideoProcessorSetStreamMirror {
                processor,
                stream,
                enable,
                flip_horizontal,
                flip_vertical,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let video1 = video.cast::<ID3D11VideoContext1>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 VideoProcessorSetStreamMirror requires ID3D11VideoContext1: {error}"
                    ))
                })?;
                unsafe {
                    video1.VideoProcessorSetStreamMirror(
                        &processor,
                        *stream,
                        *enable,
                        *flip_horizontal,
                        *flip_vertical,
                    );
                }
            }
            md::Command::VideoProcessorSetStreamRotation {
                processor,
                stream,
                enable,
                rotation,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let video1 = video.cast::<ID3D11VideoContext1>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 VideoProcessorSetStreamRotation requires ID3D11VideoContext1: {error}"
                    ))
                })?;
                unsafe {
                    video1.VideoProcessorSetStreamRotation(
                        &processor,
                        *stream,
                        *enable,
                        D3D11_VIDEO_PROCESSOR_ROTATION(*rotation),
                    );
                }
            }
            md::Command::VideoProcessorBlt {
                processor,
                output_view,
                output_frame,
                streams,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let output_view = self.video_output_view(*output_view)?.clone();
                struct VideoStreamStorage {
                    past: Vec<Option<ID3D11VideoProcessorInputView>>,
                    future: Vec<Option<ID3D11VideoProcessorInputView>>,
                    past_right: Vec<Option<ID3D11VideoProcessorInputView>>,
                    future_right: Vec<Option<ID3D11VideoProcessorInputView>>,
                }
                fn collect_views(
                    ids: &[ObjectId],
                    lookup: &impl Fn(ObjectId) -> Result<ID3D11VideoProcessorInputView, Error>,
                ) -> Result<Vec<Option<ID3D11VideoProcessorInputView>>, Error> {
                    ids.iter()
                        .map(|id| lookup(*id).map(Some))
                        .collect::<Result<Vec<_>, _>>()
                }
                let mut storage = Vec::with_capacity(streams.len());
                for stream in streams {
                    let lookup = |id: ObjectId| self.video_input_view(id).cloned();
                    storage.push(Box::new(VideoStreamStorage {
                        past: collect_views(&stream.past_frames, &lookup)?,
                        future: collect_views(&stream.future_frames, &lookup)?,
                        past_right: collect_views(&stream.past_frames_right, &lookup)?,
                        future_right: collect_views(&stream.future_frames_right, &lookup)?,
                    }));
                }
                let mut windows_streams = Vec::with_capacity(streams.len());
                for (stream, storage) in streams.iter().zip(storage.iter()) {
                    let input_surface = match stream.input_surface {
                        Some(id) => Some(self.video_input_view(id)?.clone()),
                        None => None,
                    };
                    let input_surface_right = match stream.input_surface_right {
                        Some(id) => Some(self.video_input_view(id)?.clone()),
                        None => None,
                    };
                    let windows_stream = D3D11_VIDEO_PROCESSOR_STREAM {
                        Enable: BOOL::from(stream.enable),
                        OutputIndex: stream.output_index,
                        InputFrameOrField: stream.input_frame_or_field,
                        PastFrames: stream.past_frames.len() as u32,
                        FutureFrames: stream.future_frames.len() as u32,
                        ppPastSurfaces: if storage.past.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            storage.past.as_ptr().cast_mut()
                        },
                        pInputSurface: ManuallyDrop::new(input_surface),
                        ppFutureSurfaces: if storage.future.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            storage.future.as_ptr().cast_mut()
                        },
                        ppPastSurfacesRight: if storage.past_right.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            storage.past_right.as_ptr().cast_mut()
                        },
                        pInputSurfaceRight: ManuallyDrop::new(input_surface_right),
                        ppFutureSurfacesRight: if storage.future_right.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            storage.future_right.as_ptr().cast_mut()
                        },
                    };
                    windows_streams.push(windows_stream);
                }
                let result = unsafe {
                    video.VideoProcessorBlt(
                        &processor,
                        &output_view,
                        *output_frame,
                        &windows_streams,
                    )
                };
                for stream in &mut windows_streams {
                    unsafe {
                        ManuallyDrop::drop(&mut stream.pInputSurface);
                        ManuallyDrop::drop(&mut stream.pInputSurfaceRight);
                    }
                }
                result.map_err(|error| {
                    windows_error(format!("Direct3D 11 VideoProcessorBlt failed: {error}"))
                })?;
            }
            md::Command::VideoDecoderBeginFrame1 {
                decoder,
                output_view,
                content_key,
                histogram_offsets,
                histogram_buffers,
            } => {
                let decoder_id = decoder.raw();
                let decoder = self.video_decoder(*decoder)?.clone();
                self.decoder_buffers.retain(|(id, _), _| *id != decoder_id);
                let view = self.video_decoder_view(*output_view)?.clone();
                let video3 = video.cast::<ID3D11VideoContext3>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 DecoderBeginFrame1 requires ID3D11VideoContext3: {error}"
                    ))
                })?;
                let mut buffers = Vec::with_capacity(histogram_buffers.len());
                for id in histogram_buffers {
                    match id {
                        Some(id) => buffers.push(Some(self.resource_buffer(*id)?.clone())),
                        None => buffers.push(None),
                    }
                }
                let key_pointer = if content_key.is_empty() {
                    None
                } else {
                    Some(content_key.as_ptr().cast::<c_void>())
                };
                let offsets = histogram_offsets.as_ptr();
                let result = unsafe {
                    video3.DecoderBeginFrame1(
                        &decoder,
                        &view,
                        content_key.len() as u32,
                        key_pointer,
                        histogram_offsets.len() as u32,
                        if histogram_offsets.is_empty() {
                            None
                        } else {
                            Some(offsets)
                        },
                        if buffers.is_empty() {
                            None
                        } else {
                            Some(buffers.as_ptr())
                        },
                    )
                };
                result.map_err(|error| {
                    windows_error(format!("Direct3D 11 DecoderBeginFrame1 failed: {error}"))
                })?;
            }
            md::Command::VideoDecoderSubmitBuffers1 { decoder, buffers } => {
                let decoder_id = decoder.raw();
                let decoder = self.video_decoder(*decoder)?.clone();
                let video1 = video.cast::<ID3D11VideoContext1>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 SubmitDecoderBuffers1 requires ID3D11VideoContext1: {error}"
                    ))
                })?;
                let mut ivs: Vec<Vec<u8>> = buffers
                    .iter()
                    .map(|buffer| buffer.desc.iv.clone())
                    .collect();
                let mut mappings: Vec<Vec<D3D11_VIDEO_DECODER_SUB_SAMPLE_MAPPING_BLOCK>> = buffers
                    .iter()
                    .map(|buffer| {
                        buffer
                            .desc
                            .sub_sample_mapping
                            .iter()
                            .map(|block| D3D11_VIDEO_DECODER_SUB_SAMPLE_MAPPING_BLOCK {
                                ClearSize: block.clear_size,
                                EncryptedSize: block.encrypted_size,
                            })
                            .collect()
                    })
                    .collect();
                let mut descriptors = Vec::with_capacity(buffers.len());
                for ((buffer, iv), mapping) in
                    buffers.iter().zip(ivs.iter_mut()).zip(mappings.iter_mut())
                {
                    let Some((pointer, size)) = self
                        .decoder_buffers
                        .get(&(decoder_id, buffer.desc.buffer_type))
                        .copied()
                    else {
                        return Err(windows_error(
                            "Direct3D 11 SubmitDecoderBuffers1 used a buffer that replay has not acquired",
                        ));
                    };
                    if buffer.contents.len() > size as usize {
                        return Err(windows_error(format!(
                            "Direct3D 11 decoder buffer carries {} bytes, but hardware buffer holds {size}",
                            buffer.contents.len()
                        )));
                    }
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            buffer.contents.as_ptr(),
                            pointer.cast::<u8>(),
                            buffer.contents.len(),
                        );
                    }
                    descriptors.push(D3D11_VIDEO_DECODER_BUFFER_DESC1 {
                        BufferType: D3D11_VIDEO_DECODER_BUFFER_TYPE(buffer.desc.buffer_type),
                        DataOffset: buffer.desc.data_offset,
                        DataSize: buffer.desc.data_size,
                        pIV: if iv.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            iv.as_mut_ptr().cast::<c_void>()
                        },
                        IVSize: iv.len() as u32,
                        pSubSampleMappingBlock: if mapping.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            mapping.as_mut_ptr()
                        },
                        SubSampleMappingCount: mapping.len() as u32,
                    });
                }
                let result = unsafe { video1.SubmitDecoderBuffers1(&decoder, &descriptors) };
                result.map_err(|error| {
                    windows_error(format!("Direct3D 11 SubmitDecoderBuffers1 failed: {error}"))
                })?;
            }
            md::Command::VideoDecoderSubmitBuffers2 { decoder, buffers } => {
                let decoder_id = decoder.raw();
                let decoder = self.video_decoder(*decoder)?.clone();
                let video3 = video.cast::<ID3D11VideoContext3>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 SubmitDecoderBuffers2 requires ID3D11VideoContext3: {error}"
                    ))
                })?;
                let mut ivs: Vec<Vec<u8>> = buffers
                    .iter()
                    .map(|buffer| buffer.desc.desc1.iv.clone())
                    .collect();
                let mut mappings: Vec<Vec<D3D11_VIDEO_DECODER_SUB_SAMPLE_MAPPING_BLOCK>> = buffers
                    .iter()
                    .map(|buffer| {
                        buffer
                            .desc
                            .desc1
                            .sub_sample_mapping
                            .iter()
                            .map(|block| D3D11_VIDEO_DECODER_SUB_SAMPLE_MAPPING_BLOCK {
                                ClearSize: block.clear_size,
                                EncryptedSize: block.encrypted_size,
                            })
                            .collect()
                    })
                    .collect();
                let mut descriptors = Vec::with_capacity(buffers.len());
                for ((buffer, iv), mapping) in
                    buffers.iter().zip(ivs.iter_mut()).zip(mappings.iter_mut())
                {
                    let desc = &buffer.desc.desc1;
                    let Some((pointer, size)) = self
                        .decoder_buffers
                        .get(&(decoder_id, desc.buffer_type))
                        .copied()
                    else {
                        return Err(windows_error(
                            "Direct3D 11 SubmitDecoderBuffers2 used a buffer that replay has not acquired",
                        ));
                    };
                    if buffer.contents.len() > size as usize {
                        return Err(windows_error(format!(
                            "Direct3D 11 decoder buffer carries {} bytes, but hardware buffer holds {size}",
                            buffer.contents.len()
                        )));
                    }
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            buffer.contents.as_ptr(),
                            pointer.cast::<u8>(),
                            buffer.contents.len(),
                        );
                    }
                    descriptors.push(D3D11_VIDEO_DECODER_BUFFER_DESC2 {
                        BufferType: D3D11_VIDEO_DECODER_BUFFER_TYPE(desc.buffer_type),
                        DataOffset: desc.data_offset,
                        DataSize: desc.data_size,
                        pIV: if iv.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            iv.as_mut_ptr().cast::<c_void>()
                        },
                        IVSize: iv.len() as u32,
                        pSubSampleMappingBlock: if mapping.is_empty() {
                            std::ptr::null_mut()
                        } else {
                            mapping.as_mut_ptr()
                        },
                        SubSampleMappingCount: mapping.len() as u32,
                        cBlocksStripeEncrypted: buffer.desc.encrypted_stripe_blocks,
                        cBlocksStripeClear: buffer.desc.clear_stripe_blocks,
                    });
                }
                let result = unsafe { video3.SubmitDecoderBuffers2(&decoder, &descriptors) };
                result.map_err(|error| {
                    windows_error(format!("Direct3D 11 SubmitDecoderBuffers2 failed: {error}"))
                })?;
            }
            md::Command::VideoDecoderExtension { decoder, extension } => {
                let decoder = self.video_decoder(*decoder)?.clone();
                let raw_video = Interface::as_raw(&video);
                let vtable = unsafe { &**(raw_video as *const *const ID3D11VideoContext_Vtbl) };
                let input = extension.input.clone();
                let mut output = vec![0u8; extension.output_size as usize];
                let mut resources = Vec::with_capacity(extension.resources.len());
                for id in &extension.resources {
                    match id {
                        Some(id) => resources.push(self.resource_raw(*id)?),
                        None => resources.push(std::ptr::null_mut()),
                    }
                }
                let shadow = D3D11_VIDEO_DECODER_EXTENSION {
                    Function: extension.function,
                    pPrivateInputData: if input.is_empty() {
                        std::ptr::null_mut()
                    } else {
                        input.as_ptr().cast_mut().cast::<c_void>()
                    },
                    PrivateInputDataSize: input.len() as u32,
                    pPrivateOutputData: if output.is_empty() {
                        std::ptr::null_mut()
                    } else {
                        output.as_mut_ptr().cast::<c_void>()
                    },
                    PrivateOutputDataSize: output.len() as u32,
                    ResourceCount: resources.len() as u32,
                    ppResourceList: if resources.is_empty() {
                        std::ptr::null_mut()
                    } else {
                        resources.as_mut_ptr().cast::<Option<ID3D11Resource>>()
                    },
                };
                let result = unsafe {
                    (vtable.DecoderExtension)(raw_video, Interface::as_raw(&decoder), &shadow)
                };
                if result < 0 {
                    return Err(windows_error(format!(
                        "Direct3D 11 DecoderExtension failed with 0x{:08x}",
                        result
                    )));
                }
            }
            md::Command::VideoDecoderEnableDownsampling {
                decoder,
                input_color_space,
                output,
                reference_frame_count,
            } => {
                let decoder = self.video_decoder(*decoder)?.clone();
                let video1 = video.cast::<ID3D11VideoContext1>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 DecoderEnableDownsampling requires ID3D11VideoContext1: {error}"
                    ))
                })?;
                let output = translate::video_sample_desc_to_windows(output);
                unsafe {
                    video1
                        .DecoderEnableDownsampling(
                            &decoder,
                            DXGI_COLOR_SPACE_TYPE(*input_color_space),
                            &output,
                            *reference_frame_count,
                        )
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 DecoderEnableDownsampling failed: {error}"
                            ))
                        })?;
                }
            }
            md::Command::VideoDecoderUpdateDownsampling { decoder, output } => {
                let decoder = self.video_decoder(*decoder)?.clone();
                let video1 = video.cast::<ID3D11VideoContext1>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 DecoderUpdateDownsampling requires ID3D11VideoContext1: {error}"
                    ))
                })?;
                let output = translate::video_sample_desc_to_windows(output);
                unsafe {
                    video1
                        .DecoderUpdateDownsampling(&decoder, &output)
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 DecoderUpdateDownsampling failed: {error}"
                            ))
                        })?;
                }
            }
            md::Command::VideoProcessorSetOutputExtension {
                processor,
                guid,
                data,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let guid = translate::guid_from_model(*guid);
                let pointer = if data.is_empty() {
                    std::ptr::null()
                } else {
                    data.as_ptr().cast::<c_void>()
                };
                let result = unsafe {
                    video.VideoProcessorSetOutputExtension(
                        &processor,
                        &guid,
                        data.len() as u32,
                        pointer,
                    )
                };
                if result < 0 {
                    return Err(windows_error(format!(
                        "Direct3D 11 VideoProcessorSetOutputExtension failed with 0x{:08x}",
                        result
                    )));
                }
            }
            md::Command::VideoProcessorSetStreamExtension {
                processor,
                stream,
                guid,
                data,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let guid = translate::guid_from_model(*guid);
                let pointer = if data.is_empty() {
                    std::ptr::null()
                } else {
                    data.as_ptr().cast::<c_void>()
                };
                let result = unsafe {
                    video.VideoProcessorSetStreamExtension(
                        &processor,
                        *stream,
                        &guid,
                        data.len() as u32,
                        pointer,
                    )
                };
                if result < 0 {
                    return Err(windows_error(format!(
                        "Direct3D 11 VideoProcessorSetStreamExtension failed with 0x{:08x}",
                        result
                    )));
                }
            }
            md::Command::VideoProcessorSetOutputHdrMetadata {
                processor,
                metadata_type,
                data,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let video2 = video.cast::<ID3D11VideoContext2>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 VideoProcessorSetOutputHDRMetaData requires ID3D11VideoContext2: {error}"
                    ))
                })?;
                unsafe {
                    video2.VideoProcessorSetOutputHDRMetaData(
                        &processor,
                        DXGI_HDR_METADATA_TYPE(*metadata_type),
                        data.len() as u32,
                        if data.is_empty() {
                            None
                        } else {
                            Some(data.as_ptr().cast::<c_void>())
                        },
                    );
                }
            }
            md::Command::VideoProcessorSetStreamHdrMetadata {
                processor,
                stream,
                metadata_type,
                data,
            } => {
                let processor = self.video_processor(*processor)?.clone();
                let video2 = video.cast::<ID3D11VideoContext2>().map_err(|error| {
                    windows_error(format!(
                        "Direct3D 11 VideoProcessorSetStreamHDRMetaData requires ID3D11VideoContext2: {error}"
                    ))
                })?;
                unsafe {
                    video2.VideoProcessorSetStreamHDRMetaData(
                        &processor,
                        *stream,
                        DXGI_HDR_METADATA_TYPE(*metadata_type),
                        data.len() as u32,
                        if data.is_empty() {
                            None
                        } else {
                            Some(data.as_ptr().cast::<c_void>())
                        },
                    );
                }
            }
            md::Command::VideoCryptoNegotiateKeyExchange { session, data } => {
                let session = self.video_crypto_session(*session)?.clone();
                let mut buffer = data.clone();
                let pointer = if buffer.is_empty() {
                    std::ptr::null_mut()
                } else {
                    buffer.as_mut_ptr().cast::<c_void>()
                };
                unsafe {
                    video
                        .NegotiateCryptoSessionKeyExchange(&session, buffer.len() as u32, pointer)
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 NegotiateCryptoSessionKeyExchange failed: {error}"
                            ))
                        })?;
                }
            }
            md::Command::VideoCryptoEncryptionBlt {
                session,
                source,
                destination,
                iv,
            } => {
                let session = self.video_crypto_session(*session)?.clone();
                let source = self.resource_texture2d(*source)?.clone();
                let destination = self.resource_texture2d(*destination)?.clone();
                let mut buffer = iv.clone();
                let pointer = if buffer.is_empty() {
                    None
                } else {
                    Some(buffer.as_mut_ptr().cast::<c_void>())
                };
                unsafe {
                    video.EncryptionBlt(
                        &session,
                        &source,
                        &destination,
                        buffer.len() as u32,
                        pointer,
                    );
                }
            }
            md::Command::VideoCryptoDecryptionBlt {
                session,
                source,
                destination,
                encrypted_block_info,
                content_key,
                iv,
            } => {
                let session = self.video_crypto_session(*session)?.clone();
                let source = self.resource_texture2d(*source)?.clone();
                let destination = self.resource_texture2d(*destination)?.clone();
                let info = encrypted_block_info.map(translate::encrypted_block_info_to_windows);
                let key = content_key.clone();
                let mut buffer = iv.clone();
                let key_pointer = if key.is_empty() {
                    None
                } else {
                    Some(key.as_ptr().cast::<c_void>())
                };
                let iv_pointer = if buffer.is_empty() {
                    None
                } else {
                    Some(buffer.as_mut_ptr().cast::<c_void>())
                };
                unsafe {
                    video.DecryptionBlt(
                        &session,
                        &source,
                        &destination,
                        info.as_ref().map(|value| value as *const _),
                        key.len() as u32,
                        key_pointer,
                        buffer.len() as u32,
                        iv_pointer,
                    );
                }
            }
            md::Command::VideoCryptoStartSessionKeyRefresh {
                session,
                random_number_size,
            } => {
                let session = self.video_crypto_session(*session)?.clone();
                let mut buffer = vec![0u8; *random_number_size as usize];
                let pointer = if buffer.is_empty() {
                    std::ptr::null_mut()
                } else {
                    buffer.as_mut_ptr().cast::<c_void>()
                };
                unsafe {
                    video.StartSessionKeyRefresh(&session, *random_number_size, pointer);
                }
            }
            md::Command::VideoCryptoFinishSessionKeyRefresh { session } => {
                let session = self.video_crypto_session(*session)?.clone();
                unsafe {
                    video.FinishSessionKeyRefresh(&session);
                }
            }
            md::Command::VideoCryptoGetEncryptionBltKey { session, key_size } => {
                let session = self.video_crypto_session(*session)?.clone();
                let mut buffer = vec![0u8; *key_size as usize];
                let pointer = if buffer.is_empty() {
                    std::ptr::null_mut()
                } else {
                    buffer.as_mut_ptr().cast::<c_void>()
                };
                unsafe {
                    video
                        .GetEncryptionBltKey(&session, *key_size, pointer)
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 GetEncryptionBltKey failed: {error}"
                            ))
                        })?;
                }
            }
            md::Command::VideoAuthNegotiateKeyExchange { channel, data } => {
                let channel = self.video_authenticated_channel(*channel)?.clone();
                let mut buffer = data.clone();
                let pointer = if buffer.is_empty() {
                    std::ptr::null_mut()
                } else {
                    buffer.as_mut_ptr().cast::<c_void>()
                };
                unsafe {
                    video
                        .NegotiateAuthenticatedChannelKeyExchange(
                            &channel,
                            buffer.len() as u32,
                            pointer,
                        )
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 NegotiateAuthenticatedChannelKeyExchange failed: {error}"
                            ))
                        })?;
                }
            }
            md::Command::VideoAuthQuery {
                channel,
                input,
                output_size,
            } => {
                let channel = self.video_authenticated_channel(*channel)?.clone();
                let mut output = vec![0u8; *output_size as usize];
                let input_pointer = if input.is_empty() {
                    std::ptr::null()
                } else {
                    input.as_ptr().cast::<c_void>()
                };
                let output_pointer = if output.is_empty() {
                    std::ptr::null_mut()
                } else {
                    output.as_mut_ptr().cast::<c_void>()
                };
                unsafe {
                    video
                        .QueryAuthenticatedChannel(
                            &channel,
                            input.len() as u32,
                            input_pointer,
                            output.len() as u32,
                            output_pointer,
                        )
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 QueryAuthenticatedChannel failed: {error}"
                            ))
                        })?;
                }
            }
            md::Command::VideoAuthConfigure { channel, input } => {
                let channel = self.video_authenticated_channel(*channel)?.clone();
                let input_pointer = if input.is_empty() {
                    std::ptr::null()
                } else {
                    input.as_ptr().cast::<c_void>()
                };
                let mut output = D3D11_AUTHENTICATED_CONFIGURE_OUTPUT::default();
                unsafe {
                    video
                        .ConfigureAuthenticatedChannel(
                            &channel,
                            input.len() as u32,
                            input_pointer,
                            &mut output,
                        )
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 ConfigureAuthenticatedChannel failed: {error}"
                            ))
                        })?;
                }
            }
            _ => {
                return Err(windows_error(
                    "Direct3D 11 replay routed a non-video command to the video path",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn upload_start(&self, capture: &Capture, frame: u32) -> Result<(), Error> {
        let resources: BTreeSet<ObjectId> = capture
            .contents
            .keys()
            .filter_map(|&(candidate, resource, stage)| {
                (candidate == frame && stage == godray_model::ContentStage::Start)
                    .then_some(resource)
            })
            .chain(
                capture
                    .content_reuses
                    .keys()
                    .filter_map(|&(candidate, resource, stage)| {
                        (candidate == frame && stage == godray_model::ContentStage::Start)
                            .then_some(resource)
                    }),
            )
            .collect();
        for &resource in &resources {
            let Some(data) = capture.content(frame, resource, godray_model::ContentStage::Start)
            else {
                continue;
            };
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
        for &resource in &resources {
            let Some(data) = capture.content(frame, resource, godray_model::ContentStage::Start)
            else {
                continue;
            };
            let desc = self.descriptor(resource)?;
            if !content::is_tile_pool(desc) {
                continue;
            }
            let expected = self
                .tile_pool_sizes
                .get(&resource)
                .copied()
                .unwrap_or_else(|| {
                    let md::ResourceKind::Buffer(buffer) = &desc.kind else {
                        unreachable!("tile pool is a buffer");
                    };
                    u64::from(buffer.byte_width)
                });
            let raw = self.resource_raw(resource)?;
            unsafe { content::write_tile_pool(&self.device, &self.context, raw, expected, data) }
                .map_err(|message| {
                windows_error(format!(
                    "Direct3D 11 start content for tile pool {} failed: {message}",
                    resource.raw()
                ))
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

    fn probe_history_targets(
        &self,
        context: &ID3D11DeviceContext,
        targets: &[PixelProbeTarget],
    ) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
        let mut pixels = BTreeMap::new();
        for target in targets {
            if pixels.contains_key(&target.resource) {
                continue;
            }
            let desc = self.descriptor(target.resource)?.clone();
            let raw = self.resource_raw(target.resource)?;
            let data = unsafe {
                content::read_pixel(
                    &self.device,
                    context,
                    raw,
                    &desc,
                    target.subresource,
                    target.x,
                    target.y,
                )
            }
            .map_err(|message| {
                windows_error(format!(
                    "Direct3D 11 history pixel read for resource {} failed: {message}",
                    target.resource.raw()
                ))
            })?;
            pixels.insert(target.resource, data);
        }
        Ok(pixels)
    }

    fn snapshot_render_targets(
        &self,
        context: &ID3D11DeviceContext,
    ) -> Result<Vec<RenderTargetCopy>, Error> {
        let mut targets: [Option<ID3D11RenderTargetView>;
            D3D11_SIMULTANEOUS_RENDER_TARGET_COUNT as usize] = std::array::from_fn(|_| None);
        let mut depth: Option<ID3D11DepthStencilView> = None;
        unsafe {
            context.OMGetRenderTargets(Some(&mut targets[..]), Some(std::ptr::from_mut(&mut depth)))
        };
        let mut copies = Vec::new();
        let mut seen = Vec::new();
        for view in targets.iter().flatten() {
            let resource = unsafe { view.GetResource() }.map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 history render target view has no resource: {error}"
                ))
            })?;
            self.push_render_target_copy(context, resource, &mut seen, &mut copies)?;
        }
        if let Some(view) = &depth {
            let resource = unsafe { view.GetResource() }.map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 history depth stencil view has no resource: {error}"
                ))
            })?;
            self.push_render_target_copy(context, resource, &mut seen, &mut copies)?;
        }
        Ok(copies)
    }

    fn push_render_target_copy(
        &self,
        context: &ID3D11DeviceContext,
        resource: ID3D11Resource,
        seen: &mut Vec<*mut c_void>,
        copies: &mut Vec<RenderTargetCopy>,
    ) -> Result<(), Error> {
        let raw = Interface::as_raw(&resource);
        if seen.contains(&raw) {
            return Ok(());
        }
        seen.push(raw);
        if let Ok(texture) = resource.cast::<ID3D11Texture2D>() {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut desc) };
            desc.Usage = D3D11_USAGE_DEFAULT;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = 0;
            desc.MiscFlags = 0;
            let mut snapshot: Option<ID3D11Texture2D> = None;
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut snapshot))
            }
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 history render target snapshot failed: {error}"
                ))
            })?;
            let copy = ID3D11Resource::from(snapshot.ok_or_else(|| {
                windows_error("Direct3D 11 history render target snapshot returned no texture")
            })?);
            unsafe { context.CopyResource(&copy, &resource) };
            copies.push(RenderTargetCopy { resource, copy });
            return Ok(());
        }
        if let Ok(texture) = resource.cast::<ID3D11Texture1D>() {
            let mut desc = D3D11_TEXTURE1D_DESC::default();
            unsafe { texture.GetDesc(&mut desc) };
            desc.Usage = D3D11_USAGE_DEFAULT;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = 0;
            desc.MiscFlags = 0;
            let mut snapshot: Option<ID3D11Texture1D> = None;
            unsafe {
                self.device
                    .CreateTexture1D(&desc, None, Some(&mut snapshot))
            }
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 history render target snapshot failed: {error}"
                ))
            })?;
            let copy = ID3D11Resource::from(snapshot.ok_or_else(|| {
                windows_error("Direct3D 11 history render target snapshot returned no texture")
            })?);
            unsafe { context.CopyResource(&copy, &resource) };
            copies.push(RenderTargetCopy { resource, copy });
            return Ok(());
        }
        if let Ok(texture) = resource.cast::<ID3D11Texture3D>() {
            let mut desc = D3D11_TEXTURE3D_DESC::default();
            unsafe { texture.GetDesc(&mut desc) };
            desc.Usage = D3D11_USAGE_DEFAULT;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = 0;
            desc.MiscFlags = 0;
            let mut snapshot: Option<ID3D11Texture3D> = None;
            unsafe {
                self.device
                    .CreateTexture3D(&desc, None, Some(&mut snapshot))
            }
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 history render target snapshot failed: {error}"
                ))
            })?;
            let copy = ID3D11Resource::from(snapshot.ok_or_else(|| {
                windows_error("Direct3D 11 history render target snapshot returned no texture")
            })?);
            unsafe { context.CopyResource(&copy, &resource) };
            copies.push(RenderTargetCopy { resource, copy });
        }
        Ok(())
    }

    fn restore_render_targets(context: &ID3D11DeviceContext, copies: &[RenderTargetCopy]) {
        for copy in copies {
            unsafe { context.CopyResource(&copy.resource, &copy.copy) };
        }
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
                        _ => (md::DepthStencilDesc::default(), std::ptr::null_mut()),
                    },
                    None => (md::DepthStencilDesc::default(), std::ptr::null_mut()),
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
                        _ => (md::RasterizerDesc::default(), std::ptr::null_mut()),
                    },
                    None => (md::RasterizerDesc::default(), std::ptr::null_mut()),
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
                        _ => (md::BlendDesc::default(), std::ptr::null_mut()),
                    },
                    None => (md::BlendDesc::default(), std::ptr::null_mut()),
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

    unsafe fn apply_access_batch(
        &self,
        context_raw: *mut c_void,
        vtable: &ID3D11DeviceContext_Vtbl,
        event: u32,
    ) -> Result<Option<AccessBatchRestore>, Error> {
        let Some(batch) = self.access_batch.as_ref() else {
            return Ok(None);
        };
        let Some(stages) = batch.events.get(&event) else {
            return Ok(None);
        };
        if stages.is_empty() {
            return Ok(None);
        }
        let uav_raw = Interface::as_raw(&batch.uav);
        let compute = stages
            .iter()
            .all(|probe| probe.stage == md::ShaderStage::Compute);
        if !compute
            && stages
                .iter()
                .any(|probe| probe.stage == md::ShaderStage::Compute)
        {
            return Err(windows_error(
                "Direct3D 11 access batch event mixes compute and graphics stages",
            ));
        }
        let start_slot = stages
            .iter()
            .map(|probe| probe.slot)
            .min()
            .unwrap_or_default();
        let end_slot = stages
            .iter()
            .map(|probe| probe.slot)
            .max()
            .unwrap_or_default();
        let count = end_slot
            .checked_sub(start_slot)
            .and_then(|span| span.checked_add(1))
            .ok_or_else(|| windows_error("Direct3D 11 access batch UAV slot range overflows"))?;
        let slot_count = count as usize;
        let mut old_raws = vec![std::ptr::null_mut(); slot_count];
        let bound_raws = vec![uav_raw; slot_count];
        unsafe {
            if compute {
                (vtable.CSGetUnorderedAccessViews)(
                    context_raw,
                    start_slot,
                    count,
                    old_raws.as_mut_ptr(),
                );
                (vtable.CSSetUnorderedAccessViews)(
                    context_raw,
                    start_slot,
                    count,
                    bound_raws.as_ptr(),
                    std::ptr::null(),
                );
            } else {
                (vtable.OMGetRenderTargetsAndUnorderedAccessViews)(
                    context_raw,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    start_slot,
                    count,
                    old_raws.as_mut_ptr(),
                );
                (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                    context_raw,
                    D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    start_slot,
                    count,
                    bound_raws.as_ptr(),
                    std::ptr::null(),
                );
            }
        }
        let old_views = old_raws
            .into_iter()
            .map(|raw| {
                (!raw.is_null()).then(|| unsafe { ID3D11UnorderedAccessView::from_raw(raw) })
            })
            .collect();
        let mut restore_shaders = Vec::with_capacity(stages.len());
        for probe in stages {
            let original_shader = self.shader_raw(probe.shader, probe.stage)?;
            let instances = self.bound.instances(probe.stage).to_vec();
            let mut instance_pointers = Vec::with_capacity(instances.len());
            for instance in &instances {
                instance_pointers.push(match instance {
                    Some(id) => self.class_instance_raw(*id)?,
                    None => std::ptr::null_mut(),
                });
            }
            unsafe {
                set_context_shader(
                    context_raw,
                    vtable,
                    probe.stage,
                    probe.alternate,
                    if instance_pointers.is_empty() {
                        std::ptr::null()
                    } else {
                        instance_pointers.as_ptr()
                    },
                    instance_pointers.len() as u32,
                );
            }
            restore_shaders.push((probe.stage, original_shader, instance_pointers));
        }
        Ok(Some(AccessBatchRestore {
            shaders: restore_shaders,
            compute,
            start_slot,
            old_views,
        }))
    }

    unsafe fn restore_access_batch(
        &self,
        context_raw: *mut c_void,
        vtable: &ID3D11DeviceContext_Vtbl,
        restore: AccessBatchRestore,
    ) {
        for (stage, original, instances) in restore.shaders {
            unsafe {
                set_context_shader(
                    context_raw,
                    vtable,
                    stage,
                    original,
                    if instances.is_empty() {
                        std::ptr::null()
                    } else {
                        instances.as_ptr()
                    },
                    instances.len() as u32,
                );
            }
        }
        let old_raws: Vec<*mut c_void> = restore
            .old_views
            .iter()
            .map(|view| {
                view.as_ref()
                    .map_or(std::ptr::null_mut(), Interface::as_raw)
            })
            .collect();
        let count = restore.old_views.len().try_into().unwrap_or(u32::MAX);
        unsafe {
            if restore.compute {
                (vtable.CSSetUnorderedAccessViews)(
                    context_raw,
                    restore.start_slot,
                    count,
                    old_raws.as_ptr(),
                    std::ptr::null(),
                );
            } else {
                (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                    context_raw,
                    D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    restore.start_slot,
                    count,
                    old_raws.as_ptr(),
                    std::ptr::null(),
                );
            }
        }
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
        let mut plain_ends: Vec<usize> = Vec::new();
        let mut restore_frames: Vec<RestoreFrame> = Vec::new();
        for (index, command) in commands.iter().take(count).enumerate() {
            if matches!(command, md::Command::EndEvent) {
                if plain_ends.last().copied() == Some(index) {
                    plain_ends.pop();
                    continue;
                }
                if let Some(frame) = restore_frames.pop_if(|frame| frame.end == index) {
                    unsafe { frame.context.restore(context_raw, vtable) };
                    self.bound = frame.bound;
                    continue;
                }
            }
            if let md::Command::BeginEvent { label, data } = command
                && let Some((_list, restore, skip)) =
                    md::parse_synthetic_command_list_marker(label, *data)
            {
                let end = index + skip as usize;
                if restore {
                    restore_frames.push(RestoreFrame {
                        end,
                        bound: self.bound.clone(),
                        context: ContextRestore::default(),
                    });
                } else {
                    plain_ends.push(end);
                }
                continue;
            }
            for frame in &mut restore_frames {
                frame
                    .context
                    .capture_for(context, context_raw, vtable, command);
            }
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
            let mut overdraw_restore: Option<OverdrawBatchRestore> = None;
            if is_main_context
                && let Some((shader, alternate, slot, uav_raw)) =
                    self.overdraw_batch.as_ref().and_then(|batch| {
                        batch.probes.get(&event).map(|probe| {
                            (
                                probe.shader,
                                probe.alternate,
                                probe.slot,
                                Interface::as_raw(&batch.uav),
                            )
                        })
                    })
            {
                let mut old_uav_raw: *mut c_void = std::ptr::null_mut();
                unsafe {
                    (vtable.OMGetRenderTargetsAndUnorderedAccessViews)(
                        context_raw,
                        0,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        slot,
                        1,
                        &mut old_uav_raw,
                    );
                }
                let old_uav = (!old_uav_raw.is_null())
                    .then(|| unsafe { ID3D11UnorderedAccessView::from_raw(old_uav_raw) });
                unsafe {
                    (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                        context_raw,
                        D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        slot,
                        1,
                        &uav_raw,
                        std::ptr::null(),
                    );
                }
                let original_shader = match shader {
                    Some(shader) => self.shader_raw(shader, md::ShaderStage::Pixel)?,
                    None => std::ptr::null_mut(),
                };
                let pixel_instances = if shader.is_some() {
                    self.bound.instances(md::ShaderStage::Pixel).to_vec()
                } else {
                    Vec::new()
                };
                let mut instance_pointers = Vec::with_capacity(pixel_instances.len());
                for instance in &pixel_instances {
                    instance_pointers.push(match instance {
                        Some(id) => self.class_instance_raw(*id)?,
                        None => std::ptr::null_mut(),
                    });
                }
                unsafe {
                    (vtable.PSSetShader)(
                        context_raw,
                        alternate,
                        if instance_pointers.is_empty() {
                            std::ptr::null()
                        } else {
                            instance_pointers.as_ptr()
                        },
                        instance_pointers.len() as u32,
                    );
                }
                overdraw_restore = Some(OverdrawBatchRestore {
                    slot,
                    old_uav,
                    original_shader,
                    instance_pointers,
                });
            }
            let access_restore = if is_main_context {
                unsafe { self.apply_access_batch(context_raw, vtable, event)? }
            } else {
                None
            };
            if is_main_context
                && let Some(hull) = self.hull_mirror.as_ref()
                && index + 1 == hull.event
            {
                let uav_raw = Interface::as_raw(&hull.uav);
                unsafe {
                    (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                        context_raw,
                        D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        hull.slot,
                        1,
                        &uav_raw,
                        std::ptr::null(),
                    );
                }
            }
            if is_main_context
                && let Some(probe) = self.probe.as_ref()
                && index + 1 == probe.event
            {
                let uav_raw = Interface::as_raw(&probe.uav);
                match probe.stage {
                    md::ShaderStage::Compute => unsafe {
                        (vtable.CSSetUnorderedAccessViews)(
                            context_raw,
                            probe.slot,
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
                            probe.slot,
                            1,
                            &uav_raw,
                            std::ptr::null(),
                        );
                    },
                }
            }
            let history_variants = if is_main_context && !self.history_executing {
                self.history_batch
                    .as_ref()
                    .and_then(|batch| batch.events.get(&event))
                    .filter(|config| !config.variants.is_empty())
                    .map(|config| (config.targets.clone(), config.variants.clone()))
            } else {
                None
            };
            if let Some((targets, kinds)) = history_variants {
                let copies = self.snapshot_render_targets(context)?;
                let mut results = Vec::with_capacity(kinds.len());
                for kind in kinds {
                    let Some(applied) = self.apply_variant(capture, context, kind)? else {
                        results.push(PixelVariantPixels {
                            kind,
                            pixels: BTreeMap::new(),
                        });
                        continue;
                    };
                    self.history_executing = true;
                    let outcome = self.execute_commands(
                        capture,
                        context,
                        std::slice::from_ref(command),
                        None,
                        None,
                        None,
                    );
                    self.history_executing = false;
                    outcome?;
                    flush_context(context);
                    let pixels = self.probe_history_targets(context, &targets)?;
                    Self::restore_variant(context, applied)?;
                    Self::restore_render_targets(context, &copies);
                    results.push(PixelVariantPixels { kind, pixels });
                }
                if let Some(batch) = self.history_batch.as_mut() {
                    batch.variants.insert(event, results);
                }
            }
            let active_variant = variant.filter(|target| target.event == event);
            let applied = match active_variant {
                Some(target) if is_main_context && is_draw_command(command) => {
                    self.apply_variant(capture, context, target.kind)?
                }
                _ => None,
            };
            let profile_guard = if is_main_context {
                self.profile
                    .as_ref()
                    .and_then(|profile| profile.events.get(&event))
                    .map(|entry| {
                        unsafe { (vtable.End)(context_raw, Interface::as_raw(&entry.start)) };
                        end_query_guard(context, &entry.end)
                    })
            } else {
                None
            };
            let profile_counter_guard = if is_main_context {
                self.profile
                    .as_ref()
                    .and_then(|profile| profile.events.get(&event))
                    .and_then(|entry| entry.counters.as_ref())
                    .map(|(query, _)| begin_query_guard(context, query))
            } else {
                None
            };
            let statistics_guard = if is_main_context {
                self.statistics
                    .as_ref()
                    .and_then(|statistics| statistics.queries.get(&event))
                    .map(|query| begin_query_guard(context, query))
            } else {
                None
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
                md::Command::SetPrimitiveTopology(topology) => {
                    let topology = self
                        .state_override
                        .topology
                        .map_or(*topology, |topology| topology.direct3d());
                    unsafe {
                        (vtable.IASetPrimitiveTopology)(
                            context_raw,
                            D3D_PRIMITIVE_TOPOLOGY(topology as i32),
                        );
                    }
                }
                md::Command::SetShader {
                    stage,
                    shader,
                    class_instances,
                } => {
                    let raw = match shader {
                        Some(id) => {
                            if let Some(probe) = self.probe.as_ref()
                                && *stage == probe.stage
                                && *id == probe.shader
                            {
                                probe.alternate
                            } else if let Some(hull) = self.hull_mirror.as_ref()
                                && *stage == md::ShaderStage::Hull
                                && *id == hull.shader
                            {
                                Interface::as_raw(&hull.alternate)
                            } else if let Some(vertex) = self.vertex_mirror.as_ref()
                                && *stage == md::ShaderStage::Vertex
                                && *id == vertex.shader
                            {
                                Interface::as_raw(&vertex.alternate)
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
                        None => match self.override_blend.as_ref() {
                            Some(handle) => state_handle_raw(handle),
                            None => std::ptr::null_mut(),
                        },
                    };
                    let factor = self.state_override.blend_constants.unwrap_or(*factor);
                    let sample_mask = self.state_override.sample_mask.unwrap_or(*sample_mask);
                    unsafe {
                        (vtable.OMSetBlendState)(context_raw, raw, factor.as_ptr(), sample_mask);
                    }
                }
                md::Command::SetDepthStencilState { state, stencil_ref } => {
                    let raw = match state {
                        Some(id) => self.depth_stencil_state_raw(*id)?,
                        None => match self.override_depth_stencil.as_ref() {
                            Some(handle) => state_handle_raw(handle),
                            None => std::ptr::null_mut(),
                        },
                    };
                    let stencil_ref = self
                        .state_override
                        .stencil_reference
                        .unwrap_or(*stencil_ref);
                    unsafe {
                        (vtable.OMSetDepthStencilState)(context_raw, raw, stencil_ref);
                    }
                }
                md::Command::SetRasterizerState(state) => {
                    let raw = match state {
                        Some(id) => self.rasterizer_raw(*id)?,
                        None => match self.override_rasterizer.as_ref() {
                            Some(handle) => state_handle_raw(handle),
                            None => std::ptr::null_mut(),
                        },
                    };
                    unsafe { (vtable.RSSetState)(context_raw, raw) };
                }
                md::Command::SetViewports(viewports) => {
                    let converted: Vec<D3D11_VIEWPORT> = match self.state_override.viewport {
                        Some(viewport) => vec![D3D11_VIEWPORT {
                            TopLeftX: viewport.x,
                            TopLeftY: viewport.y,
                            Width: viewport.width,
                            Height: viewport.height,
                            MinDepth: viewport.min_depth,
                            MaxDepth: viewport.max_depth,
                        }],
                        None => viewports
                            .iter()
                            .map(|viewport| D3D11_VIEWPORT {
                                TopLeftX: viewport.top_left_x,
                                TopLeftY: viewport.top_left_y,
                                Width: viewport.width,
                                Height: viewport.height,
                                MinDepth: viewport.min_depth,
                                MaxDepth: viewport.max_depth,
                            })
                            .collect(),
                    };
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
                    let converted: Vec<RECT> = match self.state_override.scissor {
                        Some(scissor) => vec![RECT {
                            left: scissor.left,
                            top: scissor.top,
                            right: scissor.right,
                            bottom: scissor.bottom,
                        }],
                        None => rects
                            .iter()
                            .map(|rect| RECT {
                                left: rect.left,
                                top: rect.top,
                                right: rect.right,
                                bottom: rect.bottom,
                            })
                            .collect(),
                    };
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
                md::Command::ClearState => {
                    unsafe { (vtable.ClearState)(context_raw) };
                    if let Some(topology) = self.state_override.topology {
                        unsafe {
                            (vtable.IASetPrimitiveTopology)(
                                context_raw,
                                D3D_PRIMITIVE_TOPOLOGY(topology.direct3d() as i32),
                            );
                        }
                    }
                    if let Some(handle) = self.override_rasterizer.as_ref() {
                        unsafe { (vtable.RSSetState)(context_raw, state_handle_raw(handle)) };
                    }
                    if let Some(viewport) = self.state_override.viewport {
                        let converted = [D3D11_VIEWPORT {
                            TopLeftX: viewport.x,
                            TopLeftY: viewport.y,
                            Width: viewport.width,
                            Height: viewport.height,
                            MinDepth: viewport.min_depth,
                            MaxDepth: viewport.max_depth,
                        }];
                        unsafe {
                            (vtable.RSSetViewports)(context_raw, 1, converted.as_ptr());
                        }
                    }
                    if let Some(scissor) = self.state_override.scissor {
                        let converted = [RECT {
                            left: scissor.left,
                            top: scissor.top,
                            right: scissor.right,
                            bottom: scissor.bottom,
                        }];
                        unsafe {
                            (vtable.RSSetScissorRects)(context_raw, 1, converted.as_ptr());
                        }
                    }
                    if self.override_depth_stencil.is_some()
                        || self.state_override.stencil_reference.is_some()
                    {
                        let raw = match self.override_depth_stencil.as_ref() {
                            Some(handle) => state_handle_raw(handle),
                            None => std::ptr::null_mut(),
                        };
                        let stencil_ref = self.state_override.stencil_reference.unwrap_or(0);
                        unsafe { (vtable.OMSetDepthStencilState)(context_raw, raw, stencil_ref) };
                    }
                    if self.override_blend.is_some()
                        || self.state_override.blend_constants.is_some()
                        || self.state_override.sample_mask.is_some()
                    {
                        let raw = match self.override_blend.as_ref() {
                            Some(handle) => state_handle_raw(handle),
                            None => std::ptr::null_mut(),
                        };
                        let factor = self.state_override.blend_constants.unwrap_or([1.0; 4]);
                        let sample_mask = self.state_override.sample_mask.unwrap_or(u32::MAX);
                        unsafe {
                            (vtable.OMSetBlendState)(context_raw, raw, factor.as_ptr(), sample_mask)
                        };
                    }
                }
                md::Command::Flush => unsafe { (vtable.Flush)(context_raw) },
                md::Command::SwapDeviceContextState { state, .. } => {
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
                    let tiles = tile_region_size.tile_count().ok_or_else(|| {
                        windows_error("Direct3D 11 UpdateTiles tile count overflow")
                    })?;
                    let expected = usize::try_from(tiles)
                        .ok()
                        .and_then(|tiles| tiles.checked_mul(65536))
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
                    self.apply_tile_pool_resize(*tile_pool, *new_size)?;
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
                    unsafe {
                        content::apply_update(
                            context,
                            resource,
                            desc,
                            *subresource,
                            destination_box.as_ref(),
                            data,
                        )
                    }
                    .map_err(windows_error)?;
                }
                md::Command::AcquireKeyedMutex { .. } | md::Command::ReleaseKeyedMutex { .. } => {}
                command @ (md::Command::VideoDecoderBeginFrame { .. }
                | md::Command::VideoDecoderGetBuffer { .. }
                | md::Command::VideoDecoderSubmitBuffers { .. }
                | md::Command::VideoDecoderReleaseBuffer { .. }
                | md::Command::VideoDecoderEndFrame { .. }
                | md::Command::VideoProcessorSetOutputTargetRect { .. }
                | md::Command::VideoProcessorSetOutputBackgroundColor { .. }
                | md::Command::VideoProcessorSetOutputColorSpace { .. }
                | md::Command::VideoProcessorSetOutputAlphaFillMode { .. }
                | md::Command::VideoProcessorSetOutputConstriction { .. }
                | md::Command::VideoProcessorSetOutputStereoMode { .. }
                | md::Command::VideoProcessorSetStreamFrameFormat { .. }
                | md::Command::VideoProcessorSetStreamColorSpace { .. }
                | md::Command::VideoProcessorSetStreamOutputRate { .. }
                | md::Command::VideoProcessorSetStreamSourceRect { .. }
                | md::Command::VideoProcessorSetStreamDestRect { .. }
                | md::Command::VideoProcessorSetStreamAlpha { .. }
                | md::Command::VideoProcessorSetStreamPalette { .. }
                | md::Command::VideoProcessorSetStreamPixelAspectRatio { .. }
                | md::Command::VideoProcessorSetStreamLumaKey { .. }
                | md::Command::VideoProcessorSetStreamStereoFormat { .. }
                | md::Command::VideoProcessorSetStreamAutoProcessingMode { .. }
                | md::Command::VideoProcessorSetStreamFilter { .. }
                | md::Command::VideoProcessorSetStreamRotation { .. }
                | md::Command::VideoProcessorSetOutputColorSpace1 { .. }
                | md::Command::VideoProcessorSetOutputShaderUsage { .. }
                | md::Command::VideoProcessorSetStreamColorSpace1 { .. }
                | md::Command::VideoProcessorSetStreamMirror { .. }
                | md::Command::VideoProcessorBlt { .. }
                | md::Command::VideoDecoderBeginFrame1 { .. }
                | md::Command::VideoDecoderSubmitBuffers1 { .. }
                | md::Command::VideoDecoderSubmitBuffers2 { .. }
                | md::Command::VideoDecoderExtension { .. }
                | md::Command::VideoDecoderEnableDownsampling { .. }
                | md::Command::VideoDecoderUpdateDownsampling { .. }
                | md::Command::VideoProcessorSetOutputExtension { .. }
                | md::Command::VideoProcessorSetStreamExtension { .. }
                | md::Command::VideoProcessorSetOutputHdrMetadata { .. }
                | md::Command::VideoProcessorSetStreamHdrMetadata { .. }
                | md::Command::VideoCryptoNegotiateKeyExchange { .. }
                | md::Command::VideoCryptoEncryptionBlt { .. }
                | md::Command::VideoCryptoDecryptionBlt { .. }
                | md::Command::VideoCryptoStartSessionKeyRefresh { .. }
                | md::Command::VideoCryptoFinishSessionKeyRefresh { .. }
                | md::Command::VideoCryptoGetEncryptionBltKey { .. }
                | md::Command::VideoAuthNegotiateKeyExchange { .. }
                | md::Command::VideoAuthQuery { .. }
                | md::Command::VideoAuthConfigure { .. }) => {
                    self.apply_video_command(context, command)?;
                }
            }
            drop(profile_counter_guard);
            drop(profile_guard);
            drop(statistics_guard);
            if let Some(restore) = overdraw_restore {
                let restore_uav = restore
                    .old_uav
                    .as_ref()
                    .map_or(std::ptr::null_mut(), Interface::as_raw);
                unsafe {
                    (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                        context_raw,
                        D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        restore.slot,
                        1,
                        &restore_uav,
                        std::ptr::null(),
                    );
                    (vtable.PSSetShader)(
                        context_raw,
                        restore.original_shader,
                        if restore.instance_pointers.is_empty() {
                            std::ptr::null()
                        } else {
                            restore.instance_pointers.as_ptr()
                        },
                        restore.instance_pointers.len() as u32,
                    );
                }
                drop(restore.old_uav);
            }
            if let Some(restore) = access_restore {
                unsafe { self.restore_access_batch(context_raw, vtable, restore) };
            }
            if let Some(applied) = applied {
                Self::restore_variant(context, applied)?;
            }
            if is_main_context {
                self.track_bound_state(capture, command)?;
            }
            let history_targets = if is_main_context && !self.history_executing {
                self.history_batch
                    .as_ref()
                    .and_then(|batch| batch.events.get(&event))
                    .map(|config| config.targets.clone())
                    .filter(|targets| !targets.is_empty())
            } else {
                None
            };
            if let Some(targets) = history_targets {
                flush_context(context);
                let pixels = self.probe_history_targets(context, &targets)?;
                if let Some(batch) = self.history_batch.as_mut() {
                    for (resource, bytes) in pixels {
                        batch.pixels.insert((event, resource), bytes);
                    }
                }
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
        md::Command::SetShader {
            stage,
            shader,
            class_instances,
        } => {
            let index = stage.code() as usize;
            bound.shaders[index] = *shader;
            bound.shader_instances[index] = class_instances.clone();
        }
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
    let vertices = godray_shader::dxbc::geometry_output_vertices_per_primitive(&shader.bytecode)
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
        md::Command::ClearState | md::Command::SwapDeviceContextState { .. } => {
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
    let mut plain_ends: Vec<usize> = Vec::new();
    let mut restore_frames: Vec<RestoreFrame> = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        if matches!(command, md::Command::EndEvent) {
            if plain_ends.last().copied() == Some(index) {
                plain_ends.pop();
                continue;
            }
            if let Some(frame) = restore_frames.pop_if(|frame| frame.end == index) {
                unsafe { frame.context.restore(context_raw, vtable) };
                scene.bound = frame.bound;
                continue;
            }
        }
        if let md::Command::BeginEvent { label, data } = command
            && let Some((_list, restore, skip)) =
                md::parse_synthetic_command_list_marker(label, *data)
        {
            let end = index + skip as usize;
            if restore {
                restore_frames.push(RestoreFrame {
                    end,
                    bound: scene.bound.clone(),
                    context: ContextRestore::default(),
                });
            } else {
                plain_ends.push(end);
            }
            continue;
        }
        for frame in &mut restore_frames {
            frame
                .context
                .capture_for(context, context_raw, vtable, command);
        }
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

pub fn stream_output_vertices(
    capture: &Capture,
    frame: u32,
    validate: bool,
    commands: &[md::Command],
) -> Result<BTreeMap<ObjectId, u64>, Error> {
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
    let vertices = probe_stream_output_vertices(&mut scene, capture, &context, &query, commands)?;
    let context_raw = Interface::as_raw(&context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    unsafe { (vtable.Flush)(context_raw) };
    Ok(vertices)
}

pub fn read_stream_output_vertices(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
) -> Result<BTreeMap<ObjectId, u64>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let limit = usize::try_from(event.saturating_sub(1))
        .unwrap_or(usize::MAX)
        .min(frame_entry.commands.len());
    stream_output_vertices(capture, frame, validate, &frame_entry.commands[..limit])
}

fn within_atomic_tolerance(
    capture: &Capture,
    id: ObjectId,
    expected: &[u8],
    actual: &[u8],
    differing: u64,
    compared: u64,
    max_difference: u8,
) -> bool {
    let Some(desc) = capture.resources.get(&id).map(|entry| &entry.resource) else {
        return false;
    };
    if matches!(desc.kind, md::ResourceKind::Buffer(_)) {
        if differing.saturating_mul(100) > compared {
            return false;
        }
        return max_difference <= 16;
    }
    let Ok(left) = crate::slices::direct3d11(desc, expected) else {
        return false;
    };
    let Ok(right) = crate::slices::direct3d11(desc, actual) else {
        return false;
    };
    let Ok(tolerance) = godray_image::compare_resource_slices(
        id.raw(),
        expected,
        actual,
        &left,
        &right,
        godray_image::ImageCompareOptions {
            absolute_tolerance: 16.0 / 255.0,
            relative_tolerance: 1.0 / 255.0,
            ignore_alpha: false,
            nan_equal: false,
        },
    ) else {
        return false;
    };
    tolerance.images.iter().all(|record| {
        record.difference.differing_pixels.saturating_mul(100) <= record.difference.pixels
    })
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
        if !content::snapshot_supported(&desc) {
            return Err(windows_error(format!(
                "Direct3D 11 resource {} has no readable content",
                resource.raw()
            )));
        }
        let raw = scene.resource_raw(resource)?;
        let data = if content::is_tile_pool(&desc) {
            let byte_width = scene
                .tile_pool_sizes
                .get(&resource)
                .copied()
                .unwrap_or_else(|| {
                    let md::ResourceKind::Buffer(buffer) = &desc.kind else {
                        unreachable!("tile pool is a buffer");
                    };
                    u64::from(buffer.byte_width)
                });
            unsafe { content::read_tile_pool(&scene.device, &scene.context, raw, byte_width) }
        } else {
            unsafe { content::read_contents(&scene.device, &scene.context, raw, &desc) }
        }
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
    scene.apply_state_override(capture, &options.state)?;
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
            let start = godray_model::ContentSource::new(frame, godray_model::ContentStage::Start);
            ids.extend(
                crate::d3d11::content_end_resources(capture, frame)
                    .into_iter()
                    .filter(|id| {
                        capture
                            .content_reuses
                            .get(&(frame, *id, godray_model::ContentStage::End))
                            != Some(&start)
                    }),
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
                let Some(captured) = capture.content(frame, id, godray_model::ContentStage::End)
                else {
                    continue;
                };
                let Some(actual_data) = actual.get(&id) else {
                    continue;
                };
                comparison.resources += 1;
                comparison.bytes += actual_data.len() as u64;
                let common = actual_data.len().min(captured.len());
                let mut differing = 0u64;
                let mut max_difference = 0u8;
                let mut first_difference = None;
                for index in 0..common {
                    let left = actual_data[index];
                    let right = captured[index];
                    if left != right {
                        differing += 1;
                        max_difference = max_difference.max(left.abs_diff(right));
                        if first_difference.is_none() {
                            first_difference = Some(index as u64);
                        }
                    }
                }
                let extra = actual_data.len().abs_diff(captured.len()) as u64;
                if extra > 0 && first_difference.is_none() {
                    first_difference = Some(common as u64);
                }
                differing += extra;
                let mut tolerance: Option<godray_image::ImageTolerance> = None;
                if let Some(image_options) = options.image_compare
                    && let Some(desc) = capture.resources.get(&id).map(|entry| &entry.resource)
                    && !matches!(desc.kind, md::ResourceKind::Buffer(_))
                {
                    match (
                        crate::slices::direct3d11(desc, captured),
                        crate::slices::direct3d11(desc, actual_data.as_slice()),
                    ) {
                        (Ok(left), Ok(right)) => {
                            match godray_image::compare_resource_slices(
                                id.raw(),
                                captured,
                                actual_data.as_slice(),
                                &left,
                                &right,
                                image_options,
                            ) {
                                Ok(result) => tolerance = Some(result),
                                Err(error) => scene.warnings.push(format!(
                                    "resource #{} image comparison skipped: {error}",
                                    id.raw()
                                )),
                            }
                        }
                        (Err(error), _) | (_, Err(error)) => scene.warnings.push(format!(
                            "resource #{} image comparison skipped: {error}",
                            id.raw()
                        )),
                    }
                }
                let raw = godray_image::ByteDifference {
                    differing,
                    max_difference,
                    first_difference,
                };
                let settled = tolerance.as_ref().map_or(
                    godray_image::ToleranceApply {
                        unresolved: raw,
                        tolerated: 0,
                    },
                    |image| image.settle(captured, actual_data.as_slice(), raw),
                );
                if let Some(result) = &tolerance {
                    comparison.images.extend(result.images.iter().cloned());
                }
                comparison.tolerated += settled.tolerated;
                if differing > 0 {
                    comparison.differing += differing;
                    if settled.unresolved.differing > 0 {
                        let within_atomic_tolerance = within_atomic_tolerance(
                            capture,
                            id,
                            captured,
                            actual_data.as_slice(),
                            settled.unresolved.differing,
                            common as u64,
                            settled.unresolved.max_difference,
                        );
                        comparison.differing_resources.push(id.raw());
                        comparison.differences.push(ComparisonDifference {
                            resource: id.raw(),
                            differing: settled.unresolved.differing,
                            compared: common as u64,
                            max_difference: settled.unresolved.max_difference,
                            within_atomic_tolerance,
                            first_difference: settled.unresolved.first_difference.unwrap_or(0),
                        });
                    }
                }
            }
            comparison.proven = comparison.resources > 0 && comparison.bytes > 0;
            comparison.identical = comparison.proven && comparison.differing == 0;
        }
        let readback = requested
            .iter()
            .filter_map(|id| actual.get(id).map(|data| (*id, data.clone())))
            .collect();
        (comparison, readback)
    };
    comparison.validation = scene.validation();
    comparison.warnings = scene.warnings.clone();
    comparison.capabilities = scene.capabilities.clone();
    Ok(ReplayOutcome {
        comparison,
        readback,
    })
}

pub fn history_probe(
    capture: &Capture,
    frame: u32,
    requests: &[PixelProbeEvent],
    validate: bool,
) -> Result<PixelProbeOutcome, Error> {
    if capture
        .event_edits
        .keys()
        .any(|(edit_frame, _, _)| *edit_frame == frame)
    {
        return Err(windows_error(
            "content edits by event cannot be combined with history probing",
        ));
    }
    let frame_entry = capture.check_replayable(frame)?;
    let mut events: BTreeMap<u32, HistoryEventConfig> = BTreeMap::new();
    for request in requests {
        if usize::try_from(request.event).is_err()
            || request.event as usize > frame_entry.commands.len()
        {
            return Err(windows_error(format!(
                "Direct3D 11 history probe event {} is past the {} recorded commands",
                request.event,
                frame_entry.commands.len()
            )));
        }
        let entry = events
            .entry(request.event)
            .or_insert_with(|| HistoryEventConfig {
                targets: Vec::new(),
                variants: Vec::new(),
            });
        for target in &request.targets {
            if !entry
                .targets
                .iter()
                .any(|existing| existing.resource == target.resource)
            {
                entry.targets.push(target.clone());
            }
        }
        for kind in &request.variants {
            if !entry.variants.contains(kind) {
                entry.variants.push(*kind);
            }
        }
    }
    let mut scene = Scene::new_instrumented(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let context = scene.context.clone();
    let mut pixels = BTreeMap::new();
    if let Some(config) = events.remove(&0) {
        flush_context(&context);
        let read = scene.probe_history_targets(&context, &config.targets)?;
        for (resource, bytes) in read {
            pixels.insert((0, resource), bytes);
        }
    }
    scene.history_batch = Some(SceneHistoryBatch {
        events,
        pixels: BTreeMap::new(),
        variants: BTreeMap::new(),
    });
    scene.execute_commands(capture, &context, &frame_entry.commands, None, None, None)?;
    flush_context(&context);
    let mut batch = scene
        .history_batch
        .take()
        .expect("Direct3D 11 history batch is installed");
    pixels.extend(std::mem::take(&mut batch.pixels));
    Ok(PixelProbeOutcome {
        pixels,
        variants: batch.variants,
    })
}

pub fn profile(
    capture: &Capture,
    frame: u32,
    validate: bool,
    counters: bool,
) -> Result<Profile, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let started = Instant::now();
    let phase_started = Instant::now();
    let mut scene = Scene::new(capture, validate)?;
    let create_nanos = phase_started.elapsed().as_nanos() as u64;
    let phase_started = Instant::now();
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let upload_nanos = phase_started.elapsed().as_nanos() as u64;
    let context = scene.context.clone();
    let profile = create_scene_profile(&scene, &frame_entry.commands, counters)?;
    if let Some(profile) = profile.as_ref() {
        let context_raw = Interface::as_raw(&context);
        let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
        unsafe { (vtable.Begin)(context_raw, Interface::as_raw(&profile.disjoint)) };
    }
    scene.profile = profile;
    let phase_started = Instant::now();
    scene.execute_commands(capture, &context, &frame_entry.commands, None, None, None)?;
    let profile = scene.profile.take();
    let samples = finish_scene_profile(&context, profile)?;
    let commands_nanos = phase_started.elapsed().as_nanos() as u64;
    let validation = scene.validation();
    let mut diagnostics = Vec::new();
    if counters
        && !samples
            .as_ref()
            .is_some_and(|samples| samples.iter().any(|sample| !sample.counters.is_empty()))
    {
        diagnostics.push(
            "profile --counters found no counters for this frame; the device or queue family may not support the requested counters".to_owned(),
        );
    }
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
        samples,
        diagnostics,
    })
}
