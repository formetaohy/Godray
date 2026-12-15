use std::collections::BTreeMap;
use std::ffi::CString;
use std::mem::ManuallyDrop;
use std::time::Instant;

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_PRIMITIVE_TOPOLOGY,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
use windows::core::{Interface, PCSTR};

use super::{content, translate};
use crate::d3d11::Capture;
use crate::file::Error;
use crate::windows::{Comparison, Profile, ProfilePhase, ValidationReport};

fn windows_error(message: impl Into<String>) -> Error {
    Error::Windows(message.into())
}

enum ResourceHandle {
    Buffer(ID3D11Buffer),
    Texture2D(ID3D11Texture2D),
}

impl ResourceHandle {
    fn raw(&self) -> *mut std::ffi::c_void {
        match self {
            Self::Buffer(buffer) => Interface::as_raw(buffer),
            Self::Texture2D(texture) => Interface::as_raw(texture),
        }
    }
}

enum ShaderHandle {
    Vertex(ID3D11VertexShader),
    Pixel(ID3D11PixelShader),
    Compute(ID3D11ComputeShader),
}

impl ShaderHandle {
    fn raw(&self) -> *mut std::ffi::c_void {
        match self {
            Self::Vertex(shader) => Interface::as_raw(shader),
            Self::Pixel(shader) => Interface::as_raw(shader),
            Self::Compute(shader) => Interface::as_raw(shader),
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

struct Scene {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    resources: BTreeMap<ObjectId, (md::ResourceDesc, ResourceHandle)>,
    shaders: BTreeMap<ObjectId, ShaderHandle>,
    input_layouts: BTreeMap<ObjectId, ID3D11InputLayout>,
    views: BTreeMap<ObjectId, ViewHandle>,
    states: BTreeMap<ObjectId, StateHandle>,
    info_queue: Option<ID3D11InfoQueue>,
}

impl Scene {
    fn new(capture: &Capture, validate: bool) -> Result<Self, Error> {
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
            shaders: BTreeMap::new(),
            input_layouts: BTreeMap::new(),
            views: BTreeMap::new(),
            states: BTreeMap::new(),
            info_queue,
        };
        scene.create_resources(capture)?;
        scene.create_shaders(capture)?;
        scene.create_input_layouts(capture)?;
        scene.create_states(capture)?;
        scene.create_views(capture)?;
        Ok(scene)
    }

    fn create_resources(&mut self, capture: &Capture) -> Result<(), Error> {
        for (&id, entry) in &capture.resources {
            let reserve = match &entry.resource.kind {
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
                md::ResourceKind::Texture2D(desc) => {
                    let windows_desc = translate::texture_desc_to_windows(desc);
                    let mut subresources = Vec::new();
                    let initial = entry.resource.initial.as_ref();
                    if let Some(data) = initial {
                        let slices =
                            crate::d3d11::texture_slices(desc, data).map_err(windows_error)?;
                        subresources.reserve(slices.len());
                        for (layout, bytes) in slices {
                            subresources.push(D3D11_SUBRESOURCE_DATA {
                                pSysMem: bytes.as_ptr().cast(),
                                SysMemPitch: layout.row_bytes,
                                SysMemSlicePitch: layout.len as u32,
                            });
                        }
                    }
                    let mut texture: Option<ID3D11Texture2D> = None;
                    unsafe {
                        self.device
                            .CreateTexture2D(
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
                                    "Direct3D 11 CreateTexture2D for resource {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    ResourceHandle::Texture2D(texture.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 CreateTexture2D returned no resource {}",
                            id.raw()
                        ))
                    })?)
                }
            };
            self.resources.insert(id, (entry.resource.clone(), reserve));
        }
        Ok(())
    }

    fn create_shaders(&mut self, capture: &Capture) -> Result<(), Error> {
        for (&id, shader) in &capture.shaders {
            let handle = match shader.stage {
                md::ShaderStage::Vertex => {
                    let mut out: Option<ID3D11VertexShader> = None;
                    unsafe {
                        self.device
                            .CreateVertexShader(
                                &shader.bytecode,
                                None::<&ID3D11ClassLinkage>,
                                Some(&mut out),
                            )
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
                md::ShaderStage::Pixel => {
                    let mut out: Option<ID3D11PixelShader> = None;
                    unsafe {
                        self.device
                            .CreatePixelShader(
                                &shader.bytecode,
                                None::<&ID3D11ClassLinkage>,
                                Some(&mut out),
                            )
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
                            .CreateComputeShader(
                                &shader.bytecode,
                                None::<&ID3D11ClassLinkage>,
                                Some(&mut out),
                            )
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
            let handle = match state {
                md::StateObject::Rasterizer(desc) => {
                    let windows_desc = translate::rasterizer_to_windows(desc);
                    let mut out: Option<ID3D11RasterizerState> = None;
                    unsafe {
                        self.device
                            .CreateRasterizerState(&windows_desc, Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateRasterizerState for state {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    StateHandle::Rasterizer(out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no rasterizer state {}",
                            id.raw()
                        ))
                    })?)
                }
                md::StateObject::DepthStencil(desc) => {
                    let windows_desc = translate::depth_stencil_state_to_windows(desc);
                    let mut out: Option<ID3D11DepthStencilState> = None;
                    unsafe {
                        self.device
                            .CreateDepthStencilState(&windows_desc, Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateDepthStencilState for state {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    StateHandle::DepthStencil(out.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 11 created no depth stencil state {}",
                            id.raw()
                        ))
                    })?)
                }
                md::StateObject::Blend(desc) => {
                    let windows_desc = translate::blend_to_windows(desc);
                    let mut out: Option<ID3D11BlendState> = None;
                    unsafe {
                        self.device
                            .CreateBlendState(&windows_desc, Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateBlendState for state {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    StateHandle::Blend(out.ok_or_else(|| {
                        windows_error(format!("Direct3D 11 created no blend state {}", id.raw()))
                    })?)
                }
                md::StateObject::Sampler(desc) => {
                    let windows_desc = translate::sampler_to_windows(desc);
                    let mut out: Option<ID3D11SamplerState> = None;
                    unsafe {
                        self.device
                            .CreateSamplerState(&windows_desc, Some(&mut out))
                            .map_err(|error| {
                                windows_error(format!(
                                    "Direct3D 11 CreateSamplerState for state {} failed: {error}",
                                    id.raw()
                                ))
                            })?;
                    }
                    StateHandle::Sampler(out.ok_or_else(|| {
                        windows_error(format!("Direct3D 11 created no sampler state {}", id.raw()))
                    })?)
                }
            };
            self.states.insert(id, handle);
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

    fn upload_start(&self, capture: &Capture, frame: u32) -> Result<(), Error> {
        for (&(candidate, resource, stage), data) in &capture.contents {
            if candidate != frame || stage != lampas_model::ContentStage::Start {
                continue;
            }
            let desc = self.descriptor(resource)?;
            let raw = self.resource_raw(resource)?;
            unsafe { content::write_contents(&self.context, raw, desc, data) }.map_err(
                |message| windows_error(format!("Direct3D 11 start content failed: {message}")),
            )?;
        }
        Ok(())
    }

    fn execute_commands(&self, commands: &[md::Command]) -> Result<(), Error> {
        let context_raw = Interface::as_raw(&self.context);
        let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
        for command in commands {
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
                md::Command::SetShader { stage, shader } => {
                    let raw = match shader {
                        Some(id) => self.shader_raw(*id, *stage)?,
                        None => std::ptr::null_mut(),
                    };
                    unsafe {
                        match stage {
                            md::ShaderStage::Vertex => {
                                (vtable.VSSetShader)(context_raw, raw, std::ptr::null(), 0)
                            }
                            md::ShaderStage::Pixel => {
                                (vtable.PSSetShader)(context_raw, raw, std::ptr::null(), 0)
                            }
                            md::ShaderStage::Compute => {
                                (vtable.CSSetShader)(context_raw, raw, std::ptr::null(), 0)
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
                    let mut rtv_pointers = Vec::with_capacity(render_targets.len());
                    for view in render_targets {
                        rtv_pointers.push(match view {
                            Some(id) => self.rtv_raw(*id)?,
                            None => std::ptr::null_mut(),
                        });
                    }
                    let depth = match depth_stencil {
                        Some(id) => self.dsv_raw(*id)?,
                        None => std::ptr::null_mut(),
                    };
                    let mut uav_pointers = Vec::with_capacity(uavs.len());
                    for view in uavs {
                        uav_pointers.push(match view {
                            Some(id) => self.uav_raw(*id)?,
                            None => std::ptr::null_mut(),
                        });
                    }
                    unsafe {
                        (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                            context_raw,
                            render_targets.len() as u32,
                            if render_targets.is_empty() {
                                std::ptr::null()
                            } else {
                                rtv_pointers.as_ptr()
                            },
                            depth,
                            *uav_start_slot,
                            uavs.len() as u32,
                            if uavs.is_empty() {
                                std::ptr::null()
                            } else {
                                uav_pointers.as_ptr()
                            },
                            if initial_counts.is_empty() {
                                std::ptr::null()
                            } else {
                                initial_counts.as_ptr()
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
                            &self.context,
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
                        content::apply_map_write(
                            &self.context,
                            raw,
                            desc,
                            *subresource,
                            *map_type,
                            data,
                        )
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
                md::Command::ClearState => unsafe { (vtable.ClearState)(context_raw) },
                md::Command::Flush => unsafe { (vtable.Flush)(context_raw) },
            }
        }
        Ok(())
    }

    fn compare(&self, capture: &Capture, frame: u32) -> Result<(usize, u64, u64, Vec<u32>), Error> {
        let mut resources = 0usize;
        let mut bytes = 0u64;
        let mut differing = 0u64;
        let mut differing_resources = Vec::new();
        for (&(candidate, resource, stage), expected) in &capture.contents {
            if candidate != frame || stage != lampas_model::ContentStage::End {
                continue;
            }
            let desc = self.descriptor(resource)?;
            let raw = self.resource_raw(resource)?;
            let actual = unsafe { content::read_contents(&self.device, &self.context, raw, desc) }
                .map_err(|message| {
                    windows_error(format!(
                        "Direct3D 11 replay could not read resource {} end content: {message}",
                        resource.raw()
                    ))
                })?;
            resources += 1;
            bytes += expected.len() as u64;
            let mut resource_differing = 0u64;
            let common = expected.len().min(actual.len());
            for index in 0..common {
                if expected[index] != actual[index] {
                    resource_differing += 1;
                }
            }
            resource_differing += expected.len().abs_diff(actual.len()) as u64;
            if resource_differing > 0 {
                differing += resource_differing;
                differing_resources.push(resource.raw());
            }
        }
        Ok((resources, bytes, differing, differing_resources))
    }

    fn validation(&self) -> Option<ValidationReport> {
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

pub fn replay(
    capture: &Capture,
    frame: u32,
    compare: bool,
    validate: bool,
) -> Result<Comparison, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let started = Instant::now();
    let scene = Scene::new(capture, validate)?;
    scene.upload_start(capture, frame)?;
    scene.execute_commands(&frame_entry.commands)?;
    let (resources, bytes, differing, differing_resources) = if compare {
        scene.compare(capture, frame)?
    } else {
        (0, 0, 0, Vec::new())
    };
    let validation = scene.validation();
    let _ = started.elapsed();
    Ok(Comparison {
        resources,
        bytes,
        differing,
        differing_resources,
        identical: differing == 0,
        validation,
    })
}

pub fn profile(capture: &Capture, frame: u32, validate: bool) -> Result<Profile, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let started = Instant::now();
    let phase_started = Instant::now();
    let scene = Scene::new(capture, validate)?;
    let create_nanos = phase_started.elapsed().as_nanos() as u64;
    let phase_started = Instant::now();
    scene.upload_start(capture, frame)?;
    let upload_nanos = phase_started.elapsed().as_nanos() as u64;
    let phase_started = Instant::now();
    scene.execute_commands(&frame_entry.commands)?;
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
