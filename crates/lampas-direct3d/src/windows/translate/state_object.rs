use std::any::Any;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::ManuallyDrop;

use lampas_core::ObjectId;
use lampas_model::direct3d as md;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::{BOOL, Interface, PCWSTR};

use super::pipeline;

fn wide_string(pointer: PCWSTR, what: &str) -> Result<String, String> {
    if pointer.0.is_null() {
        return Err(format!("Direct3D 12 {what} has a null string"));
    }
    let mut length = 0usize;
    unsafe {
        while *pointer.0.add(length) != 0 {
            length += 1;
        }
        let slice = std::slice::from_raw_parts(pointer.0, length);
        String::from_utf16(slice).map_err(|_| format!("Direct3D 12 {what} is not valid UTF-16"))
    }
}

fn c_string(pointer: *const u8, what: &str) -> Result<String, String> {
    if pointer.is_null() {
        return Err(format!("Direct3D 12 {what} has a null string"));
    }
    let mut length = 0usize;
    unsafe {
        while *pointer.add(length) != 0 {
            length += 1;
        }
        let slice = std::slice::from_raw_parts(pointer, length);
        std::str::from_utf8(slice)
            .map(str::to_owned)
            .map_err(|_| format!("Direct3D 12 {what} is not valid UTF-8"))
    }
}

fn read_linkage_elements(
    desc: &crate::windows::agility::OutputLinkageSignatureDesc,
) -> Result<Vec<md::OutputLinkageElement>, String> {
    if desc.num_elements == 0 {
        return Ok(Vec::new());
    }
    if desc.elements.is_null() {
        return Err("Direct3D 12 output linkage elements are null".to_owned());
    }
    let mut elements = Vec::with_capacity(desc.num_elements as usize);
    for element in unsafe { std::slice::from_raw_parts(desc.elements, desc.num_elements as usize) }
    {
        elements.push(md::OutputLinkageElement {
            semantic_name: c_string(element.semantic_name, "output linkage semantic name")?,
            semantic_index: element.semantic_index,
            start_component: element.start_component,
            component_count: element.component_count,
        });
    }
    Ok(elements)
}

fn optional_wide_string(pointer: PCWSTR, what: &str) -> Result<Option<String>, String> {
    if pointer.0.is_null() {
        Ok(None)
    } else {
        Ok(Some(wide_string(pointer, what)?))
    }
}

fn read_bytecode(bytecode: &D3D12_SHADER_BYTECODE, what: &str) -> Result<Vec<u8>, String> {
    if bytecode.BytecodeLength == 0 {
        return Ok(Vec::new());
    }
    if bytecode.pShaderBytecode.is_null() {
        return Err(format!("Direct3D 12 {what} has a null bytecode pointer"));
    }
    Ok(unsafe {
        std::slice::from_raw_parts(
            bytecode.pShaderBytecode.cast::<u8>(),
            bytecode.BytecodeLength,
        )
    }
    .to_vec())
}

fn read_exports(
    count: u32,
    pointer: *const D3D12_EXPORT_DESC,
    what: &str,
) -> Result<Vec<md::ShaderExport>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err(format!("Direct3D 12 {what} exports are null"));
    }
    let raw = unsafe { std::slice::from_raw_parts(pointer, count as usize) };
    let mut exports = Vec::with_capacity(raw.len());
    for entry in raw {
        exports.push(md::ShaderExport {
            name: wide_string(entry.Name, "state object export name")?,
            rename: optional_wide_string(entry.ExportToRename, "state object export rename")?,
            flags: entry.Flags.0 as u32,
        });
    }
    Ok(exports)
}

fn read_export_names(
    count: u32,
    pointer: *const PCWSTR,
    what: &str,
) -> Result<Vec<String>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err(format!("Direct3D 12 {what} export list is null"));
    }
    let raw = unsafe { std::slice::from_raw_parts(pointer, count as usize) };
    raw.iter()
        .map(|pointer| wide_string(*pointer, "state object export name"))
        .collect()
}

fn read_node_id(id: &D3D12_NODE_ID) -> Result<md::NodeId, String> {
    Ok(md::NodeId {
        name: wide_string(id.Name, "work graph node name")?,
        array_index: id.ArrayIndex,
    })
}

fn optional_node_id(pointer: *const D3D12_NODE_ID) -> Result<Option<md::NodeId>, String> {
    if pointer.is_null() {
        Ok(None)
    } else {
        Ok(Some(read_node_id(unsafe { &*pointer })?))
    }
}

fn optional_u32(pointer: *const u32) -> Option<u32> {
    if pointer.is_null() {
        None
    } else {
        Some(unsafe { *pointer })
    }
}

fn optional_bool(pointer: *const BOOL) -> Option<bool> {
    if pointer.is_null() {
        None
    } else {
        Some(unsafe { *pointer }.0 != 0)
    }
}

fn optional_grid(pointer: *const u32) -> Option<[u32; 3]> {
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { [*pointer, *pointer.add(1), *pointer.add(2)] })
}

fn read_output_overrides(
    count: u32,
    pointer: *const D3D12_NODE_OUTPUT_OVERRIDES,
) -> Result<Vec<md::NodeOutputOverride>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if pointer.is_null() {
        return Err("Direct3D 12 work graph output overrides are null".to_owned());
    }
    let raw = unsafe { std::slice::from_raw_parts(pointer, count as usize) };
    let mut overrides = Vec::with_capacity(raw.len());
    for entry in raw {
        overrides.push(md::NodeOutputOverride {
            output_index: entry.OutputIndex,
            new_name: optional_node_id(entry.pNewName)?,
            allow_sparse_nodes: optional_bool(entry.pAllowSparseNodes),
            max_records: optional_u32(entry.pMaxRecords),
            max_records_shared_with_output_index: optional_u32(
                entry.pMaxRecordsSharedWithOutputIndex,
            ),
        });
    }
    Ok(overrides)
}

fn parse_graphics_subobject(
    kind: i32,
    desc: *const c_void,
) -> Result<md::PipelineSubobject, String> {
    if desc.is_null() {
        return Err(format!(
            "Direct3D 12 state object subobject type {kind} descriptor is null"
        ));
    }
    let subobject = match kind {
        14 => md::PipelineSubobject::StreamOutput(pipeline::stream_output_from_windows(unsafe {
            &*desc.cast::<D3D12_STREAM_OUTPUT_DESC>()
        })?),
        15 => md::PipelineSubobject::Blend(Box::new(pipeline::blend_from_windows(unsafe {
            &*desc.cast::<D3D12_BLEND_DESC>()
        }))),
        16 => md::PipelineSubobject::SampleMask(unsafe {
            (*desc.cast::<D3D12_SAMPLE_MASK>()).SampleMask
        }),
        17 => md::PipelineSubobject::Rasterizer(pipeline::rasterizer_from_windows(unsafe {
            &*desc.cast::<D3D12_RASTERIZER_DESC>()
        })),
        18 => md::PipelineSubobject::DepthStencil(pipeline::depth_stencil_from_windows(unsafe {
            &*desc.cast::<D3D12_DEPTH_STENCIL_DESC>()
        })),
        19 => md::PipelineSubobject::InputLayout(pipeline::input_layout_from_windows(unsafe {
            &*desc.cast::<D3D12_INPUT_LAYOUT_DESC>()
        })?),
        20 => md::PipelineSubobject::IbStripCutValue(unsafe {
            (*desc.cast::<D3D12_INDEX_BUFFER_STRIP_CUT_VALUE>()).0 as u32
        }),
        21 => md::PipelineSubobject::PrimitiveTopology(unsafe {
            (*desc.cast::<D3D12_PRIMITIVE_TOPOLOGY_TYPE>()).0 as u32
        }),
        22 => {
            let value = unsafe { &*desc.cast::<D3D12_RT_FORMAT_ARRAY>() };
            let mut formats = [0u32; 8];
            for (format, source) in formats.iter_mut().zip(value.RTFormats.iter()) {
                *format = source.0 as u32;
            }
            md::PipelineSubobject::RenderTargetFormats {
                num_render_targets: value.NumRenderTargets,
                formats,
            }
        }
        23 => md::PipelineSubobject::DepthStencilFormat(unsafe {
            (*desc.cast::<D3D12_DEPTH_STENCIL_FORMAT>())
                .DepthStencilFormat
                .0 as u32
        }),
        24 => {
            let value = unsafe { &*desc.cast::<DXGI_SAMPLE_DESC>() };
            md::PipelineSubobject::SampleDesc {
                count: value.Count,
                quality: value.Quality,
            }
        }
        27 => md::PipelineSubobject::DepthStencil1(pipeline::depth_stencil_from_windows1(unsafe {
            &*desc.cast::<D3D12_DEPTH_STENCIL_DESC1>()
        })),
        28 => {
            let value = unsafe { &*desc.cast::<D3D12_VIEW_INSTANCING_DESC>() };
            let mut locations = Vec::with_capacity(value.ViewInstanceCount as usize);
            if value.ViewInstanceCount != 0 {
                if value.pViewInstanceLocations.is_null() {
                    return Err(
                        "Direct3D 12 state object view instancing locations are null".to_owned(),
                    );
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
        30 => md::PipelineSubobject::DepthStencil2(pipeline::depth_stencil_from_windows2(unsafe {
            &*desc.cast::<D3D12_DEPTH_STENCIL_DESC2>()
        })),
        _ => {
            return Err(format!(
                "Direct3D 12 state graphics subobject type {kind} is not supported"
            ));
        }
    };
    Ok(subobject)
}

struct RawNode {
    kind: i32,
    desc: *const c_void,
}

struct ParseContext<'a> {
    resolve_root: &'a mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
    resolve_collection: &'a mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
    resolve_session: &'a mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
    raw_nodes: Vec<RawNode>,
    parsed: Vec<Option<md::StateSubobject>>,
    index_by_pointer: BTreeMap<usize, u32>,
}

impl ParseContext<'_> {
    fn index_for_subobject(
        &mut self,
        pointer: *const D3D12_STATE_SUBOBJECT,
    ) -> Result<u32, String> {
        if pointer.is_null() {
            return Err("Direct3D 12 state object referenced a null subobject".to_owned());
        }
        let key = pointer as usize;
        if let Some(index) = self.index_by_pointer.get(&key) {
            return Ok(*index);
        }
        let raw = unsafe { *pointer };
        let index = self.raw_nodes.len() as u32;
        self.index_by_pointer.insert(key, index);
        self.raw_nodes.push(RawNode {
            kind: raw.Type.0,
            desc: raw.pDesc,
        });
        self.parsed.push(None);
        Ok(index)
    }

    fn parse_node(&mut self, index: usize) -> Result<(), String> {
        let kind = self.raw_nodes[index].kind;
        let desc = self.raw_nodes[index].desc;
        let subobject = match kind {
            0 => {
                if desc.is_null() {
                    return Err("Direct3D 12 state object config descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_STATE_OBJECT_CONFIG>() };
                md::StateSubobject::StateObjectConfig {
                    flags: value.Flags.0 as u32,
                }
            }
            1 => {
                if desc.is_null() {
                    return Err("Direct3D 12 global root signature descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_GLOBAL_ROOT_SIGNATURE>() };
                let root: &Option<ID3D12RootSignature> = &value.pGlobalRootSignature;
                let pointer = root
                    .as_ref()
                    .map_or(std::ptr::null_mut(), Interface::as_raw);
                md::StateSubobject::GlobalRootSignature {
                    root_signature: (self.resolve_root)(pointer)?,
                }
            }
            2 => {
                if desc.is_null() {
                    return Err("Direct3D 12 local root signature descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_LOCAL_ROOT_SIGNATURE>() };
                let root: &Option<ID3D12RootSignature> = &value.pLocalRootSignature;
                let pointer = root
                    .as_ref()
                    .map_or(std::ptr::null_mut(), Interface::as_raw);
                md::StateSubobject::LocalRootSignature {
                    root_signature: (self.resolve_root)(pointer)?,
                }
            }
            3 => {
                if desc.is_null() {
                    return Err("Direct3D 12 node mask descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_NODE_MASK>() };
                md::StateSubobject::NodeMask {
                    node_mask: value.NodeMask,
                }
            }
            5 => {
                if desc.is_null() {
                    return Err("Direct3D 12 DXIL library descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_DXIL_LIBRARY_DESC>() };
                md::StateSubobject::DxilLibrary {
                    library: read_bytecode(&value.DXILLibrary, "DXIL library")?,
                    exports: read_exports(value.NumExports, value.pExports, "DXIL library")?,
                }
            }
            6 => {
                if desc.is_null() {
                    return Err("Direct3D 12 existing collection descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_EXISTING_COLLECTION_DESC>() };
                let collection: &Option<ID3D12StateObject> = &value.pExistingCollection;
                let pointer = collection
                    .as_ref()
                    .map_or(std::ptr::null_mut(), Interface::as_raw);
                md::StateSubobject::ExistingCollection {
                    collection: (self.resolve_collection)(pointer)?,
                    exports: read_exports(value.NumExports, value.pExports, "existing collection")?,
                }
            }
            7 => {
                if desc.is_null() {
                    return Err("Direct3D 12 subobject association descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_SUBOBJECT_TO_EXPORTS_ASSOCIATION>() };
                let subobject = self.index_for_subobject(value.pSubobjectToAssociate)?;
                md::StateSubobject::SubobjectToExportsAssociation {
                    subobject,
                    exports: read_export_names(value.NumExports, value.pExports, "association")?,
                }
            }
            8 => {
                if desc.is_null() {
                    return Err(
                        "Direct3D 12 DXIL subobject association descriptor is null".to_owned()
                    );
                }
                let value = unsafe { &*desc.cast::<D3D12_DXIL_SUBOBJECT_TO_EXPORTS_ASSOCIATION>() };
                md::StateSubobject::DxilSubobjectToExportsAssociation {
                    subobject_name: wide_string(
                        value.SubobjectToAssociate,
                        "subobject association name",
                    )?,
                    exports: read_export_names(value.NumExports, value.pExports, "association")?,
                }
            }
            9 => {
                if desc.is_null() {
                    return Err("Direct3D 12 raytracing shader config is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_RAYTRACING_SHADER_CONFIG>() };
                md::StateSubobject::RaytracingShaderConfig {
                    max_payload_size: value.MaxPayloadSizeInBytes,
                    max_attribute_size: value.MaxAttributeSizeInBytes,
                }
            }
            10 => {
                if desc.is_null() {
                    return Err("Direct3D 12 raytracing pipeline config is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_RAYTRACING_PIPELINE_CONFIG>() };
                md::StateSubobject::RaytracingPipelineConfig {
                    max_trace_recursion_depth: value.MaxTraceRecursionDepth,
                }
            }
            11 => {
                if desc.is_null() {
                    return Err("Direct3D 12 hit group descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_HIT_GROUP_DESC>() };
                md::StateSubobject::HitGroup {
                    export_name: wide_string(value.HitGroupExport, "hit group export")?,
                    kind: value.Type.0 as u32,
                    any_hit: optional_wide_string(value.AnyHitShaderImport, "hit group any hit")?,
                    closest_hit: optional_wide_string(
                        value.ClosestHitShaderImport,
                        "hit group closest hit",
                    )?,
                    intersection: optional_wide_string(
                        value.IntersectionShaderImport,
                        "hit group intersection",
                    )?,
                }
            }
            12 => {
                if desc.is_null() {
                    return Err("Direct3D 12 raytracing pipeline config1 is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_RAYTRACING_PIPELINE_CONFIG1>() };
                md::StateSubobject::RaytracingPipelineConfig1 {
                    max_trace_recursion_depth: value.MaxTraceRecursionDepth,
                    flags: value.Flags.0 as u32,
                }
            }
            13 => {
                if desc.is_null() {
                    return Err("Direct3D 12 work graph descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_WORK_GRAPH_DESC>() };
                let mut entrypoints = Vec::new();
                if value.NumEntrypoints != 0 {
                    if value.pEntrypoints.is_null() {
                        return Err("Direct3D 12 work graph entrypoints are null".to_owned());
                    }
                    for id in unsafe {
                        std::slice::from_raw_parts(
                            value.pEntrypoints,
                            value.NumEntrypoints as usize,
                        )
                    } {
                        entrypoints.push(read_node_id(id)?);
                    }
                }
                let mut nodes = Vec::new();
                if value.NumExplicitlyDefinedNodes != 0 {
                    if value.pExplicitlyDefinedNodes.is_null() {
                        return Err("Direct3D 12 work graph nodes are null".to_owned());
                    }
                    for node in unsafe {
                        std::slice::from_raw_parts(
                            value.pExplicitlyDefinedNodes,
                            value.NumExplicitlyDefinedNodes as usize,
                        )
                    } {
                        let shader = unsafe { node.Anonymous.Shader };
                        let overrides_type = shader.OverridesType.0 as u32;
                        let overrides = match shader.OverridesType.0 {
                            0 => md::NodeOverrides {
                                local_root_arguments_table_index: None,
                                program_entry: None,
                                new_name: None,
                                share_input_of: None,
                                dispatch_grid: None,
                                max_dispatch_grid: None,
                                output_overrides: Vec::new(),
                            },
                            1 => {
                                let pointer =
                                    unsafe { shader.Anonymous.pBroadcastingLaunchOverrides };
                                if pointer.is_null() {
                                    return Err(
                                        "Direct3D 12 broadcasting launch overrides are null"
                                            .to_owned(),
                                    );
                                }
                                let value = unsafe { &*pointer };
                                md::NodeOverrides {
                                    local_root_arguments_table_index: optional_u32(
                                        value.pLocalRootArgumentsTableIndex,
                                    ),
                                    program_entry: optional_bool(value.pProgramEntry),
                                    new_name: optional_node_id(value.pNewName)?,
                                    share_input_of: optional_node_id(value.pShareInputOf)?,
                                    dispatch_grid: optional_grid(value.pDispatchGrid),
                                    max_dispatch_grid: optional_grid(value.pMaxDispatchGrid),
                                    output_overrides: read_output_overrides(
                                        value.NumOutputOverrides,
                                        value.pOutputOverrides,
                                    )?,
                                }
                            }
                            2..=4 => {
                                let (local, entry, new_name, share, count, outputs) =
                                    if shader.OverridesType.0 == 2 {
                                        let pointer =
                                            unsafe { shader.Anonymous.pCoalescingLaunchOverrides };
                                        if pointer.is_null() {
                                            return Err(
                                                "Direct3D 12 coalescing launch overrides are null"
                                                    .to_owned(),
                                            );
                                        }
                                        let value = unsafe { &*pointer };
                                        (
                                            value.pLocalRootArgumentsTableIndex,
                                            value.pProgramEntry,
                                            value.pNewName,
                                            value.pShareInputOf,
                                            value.NumOutputOverrides,
                                            value.pOutputOverrides,
                                        )
                                    } else if shader.OverridesType.0 == 3 {
                                        let pointer =
                                            unsafe { shader.Anonymous.pThreadLaunchOverrides };
                                        if pointer.is_null() {
                                            return Err(
                                                "Direct3D 12 thread launch overrides are null"
                                                    .to_owned(),
                                            );
                                        }
                                        let value = unsafe { &*pointer };
                                        (
                                            value.pLocalRootArgumentsTableIndex,
                                            value.pProgramEntry,
                                            value.pNewName,
                                            value.pShareInputOf,
                                            value.NumOutputOverrides,
                                            value.pOutputOverrides,
                                        )
                                    } else {
                                        let pointer =
                                            unsafe { shader.Anonymous.pCommonComputeNodeOverrides };
                                        if pointer.is_null() {
                                            return Err(
                                                "Direct3D 12 common compute overrides are null"
                                                    .to_owned(),
                                            );
                                        }
                                        let value = unsafe { &*pointer };
                                        (
                                            value.pLocalRootArgumentsTableIndex,
                                            value.pProgramEntry,
                                            value.pNewName,
                                            value.pShareInputOf,
                                            value.NumOutputOverrides,
                                            value.pOutputOverrides,
                                        )
                                    };
                                md::NodeOverrides {
                                    local_root_arguments_table_index: optional_u32(local),
                                    program_entry: optional_bool(entry),
                                    new_name: optional_node_id(new_name)?,
                                    share_input_of: optional_node_id(share)?,
                                    dispatch_grid: None,
                                    max_dispatch_grid: None,
                                    output_overrides: read_output_overrides(count, outputs)?,
                                }
                            }
                            value => {
                                return Err(format!(
                                    "Direct3D 12 node override type {value} is not supported"
                                ));
                            }
                        };
                        nodes.push(md::WorkGraphNode {
                            node_type: node.NodeType.0 as u32,
                            shader: wide_string(shader.Shader, "work graph node shader")?,
                            overrides_type,
                            overrides,
                        });
                    }
                }
                md::StateSubobject::WorkGraph {
                    program_name: wide_string(value.ProgramName, "work graph program name")?,
                    flags: value.Flags.0 as u32,
                    entrypoints,
                    nodes,
                }
            }
            14..=24 | 27 | 28 | 30 => {
                md::StateSubobject::Graphics(Box::new(parse_graphics_subobject(kind, desc)?))
            }
            26 => {
                if desc.is_null() {
                    return Err("Direct3D 12 state object flags descriptor is null".to_owned());
                }
                md::StateSubobject::Flags {
                    flags: unsafe { *desc.cast::<u32>() },
                }
            }
            29 => {
                if desc.is_null() {
                    return Err("Direct3D 12 generic program descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<D3D12_GENERIC_PROGRAM_DESC>() };
                let mut subobjects = Vec::new();
                if value.NumSubobjects != 0 {
                    if value.ppSubobjects.is_null() {
                        return Err("Direct3D 12 generic program subobjects are null".to_owned());
                    }
                    for pointer in unsafe {
                        std::slice::from_raw_parts(value.ppSubobjects, value.NumSubobjects as usize)
                    } {
                        subobjects.push(self.index_for_subobject(*pointer)?);
                    }
                }
                md::StateSubobject::GenericProgram {
                    program_name: wide_string(value.ProgramName, "generic program name")?,
                    exports: read_export_names(
                        value.NumExports,
                        value.pExports,
                        "generic program",
                    )?,
                    subobjects,
                }
            }
            31 | 32 => {
                if desc.is_null() {
                    return Err(
                        "Direct3D 12 serialized root signature descriptor is null".to_owned()
                    );
                }
                let value =
                    unsafe { &*desc.cast::<crate::windows::agility::SerializedRootSignature>() };
                if value.size_in_bytes != 0 && value.blob.is_null() {
                    return Err("Direct3D 12 serialized root signature blob is null".to_owned());
                }
                let blob = if value.size_in_bytes == 0 {
                    Vec::new()
                } else {
                    unsafe {
                        std::slice::from_raw_parts(value.blob.cast::<u8>(), value.size_in_bytes)
                    }
                    .to_vec()
                };
                if kind == 31 {
                    md::StateSubobject::GlobalSerializedRootSignature { blob }
                } else {
                    md::StateSubobject::LocalSerializedRootSignature { blob }
                }
            }
            37 => {
                if desc.is_null() {
                    return Err(
                        "Direct3D 12 partial graphics program descriptor is null".to_owned()
                    );
                }
                let value =
                    unsafe { &*desc.cast::<crate::windows::agility::PartialGraphicsProgramDesc>() };
                let mut subobjects = Vec::new();
                if value.num_subobjects != 0 {
                    if value.subobjects.is_null() {
                        return Err(
                            "Direct3D 12 partial graphics program subobjects are null".to_owned()
                        );
                    }
                    for pointer in unsafe {
                        std::slice::from_raw_parts(value.subobjects, value.num_subobjects as usize)
                    } {
                        subobjects.push(
                            self.index_for_subobject((*pointer).cast::<D3D12_STATE_SUBOBJECT>())?,
                        );
                    }
                }
                md::StateSubobject::PartialGraphicsProgram {
                    program_name: wide_string(
                        PCWSTR(value.program_name),
                        "partial graphics program name",
                    )?,
                    exports: read_export_names(
                        value.num_exports,
                        value.exports.cast::<PCWSTR>(),
                        "partial graphics program",
                    )?,
                    subobjects,
                    program_type: value.program_type as u32,
                }
            }
            38 => {
                if desc.is_null() {
                    return Err(
                        "Direct3D 12 output linkage signature descriptor is null".to_owned()
                    );
                }
                let value =
                    unsafe { &*desc.cast::<crate::windows::agility::OutputLinkageSignatureDesc>() };
                md::StateSubobject::OutputLinkageSignature {
                    elements: read_linkage_elements(value)?,
                }
            }
            39 => {
                if desc.is_null() {
                    return Err(
                        "Direct3D 12 prerasterization output linkage signature descriptor is null"
                            .to_owned(),
                    );
                }
                let value =
                    unsafe { &*desc.cast::<crate::windows::agility::OutputLinkageSignatureDesc>() };
                md::StateSubobject::PrerasterizationOutputLinkageSignature {
                    elements: read_linkage_elements(value)?,
                }
            }
            40 => {
                if desc.is_null() {
                    return Err(
                        "Direct3D 12 prerasterization shaders partial program fields are null"
                            .to_owned(),
                    );
                }
                let value = unsafe {
                    &*desc.cast::<crate::windows::agility::PrerasterizationShadersPartialProgramFieldsDesc>()
                };
                md::StateSubobject::PrerasterizationShadersPartialProgramFields {
                    exclude_ps: value.exclude_ps != 0,
                    late_link_input_layout_subobject: value.late_link_input_layout_subobject != 0,
                }
            }
            41 => {
                if desc.is_null() {
                    return Err(
                        "Direct3D 12 pixel shader partial program fields are null".to_owned()
                    );
                }
                let value = unsafe {
                    &*desc.cast::<crate::windows::agility::PixelShaderPartialProgramFieldsDesc>()
                };
                md::StateSubobject::PixelShaderPartialProgramFields {
                    line_rasterization_mode: value.line_rasterization_mode as u32,
                    forced_sample_count: value.forced_sample_count,
                    alpha_to_coverage_enable: value.alpha_to_coverage_enable != 0,
                    dual_source_blend_enable: value.dual_source_blend_enable != 0,
                    late_link_rasterizer_subobject: value.late_link_rasterizer_subobject != 0,
                    late_link_blend_subobject: value.late_link_blend_subobject != 0,
                    late_link_sample_mask_subobject: value.late_link_sample_mask_subobject != 0,
                    late_link_sample_desc_subobject: value.late_link_sample_desc_subobject != 0,
                    late_link_depth_stencil_format_subobject: value
                        .late_link_depth_stencil_format_subobject
                        != 0,
                    late_link_render_target_format_subobject: value
                        .late_link_render_target_format_subobject
                        != 0,
                    late_link_depth_stencil_subobject: value.late_link_depth_stencil_subobject != 0,
                }
            }
            42 => {
                if desc.is_null() {
                    return Err("Direct3D 12 MLIR program descriptor is null".to_owned());
                }
                let value = unsafe { &*desc.cast::<crate::windows::agility::MlirProgramDesc>() };
                if value.bytecode_size_in_bytes != 0 && value.bytecode.is_null() {
                    return Err("Direct3D 12 MLIR program bytecode is null".to_owned());
                }
                let bytecode = if value.bytecode_size_in_bytes == 0 {
                    Vec::new()
                } else {
                    unsafe {
                        std::slice::from_raw_parts(
                            value.bytecode.cast::<u8>(),
                            value.bytecode_size_in_bytes,
                        )
                    }
                    .to_vec()
                };
                md::StateSubobject::MlirProgram {
                    program_name: wide_string(PCWSTR(value.program_name), "MLIR program name")?,
                    bytecode,
                }
            }
            43 => {
                if desc.is_null() {
                    return Err("Direct3D 12 PSDB descriptor is null".to_owned());
                }
                let value = unsafe {
                    &*desc.cast::<crate::windows::agility::ShaderCacheSessionSubobjectDesc>()
                };
                md::StateSubobject::Psdb {
                    session: (self.resolve_session)(value.session)?,
                    flags: value.flags,
                }
            }
            36 => {
                if desc.is_null() {
                    return Err(
                        "Direct3D 12 existing collection by key descriptor is null".to_owned()
                    );
                }
                let value = unsafe {
                    &*desc.cast::<crate::windows::agility::ExistingCollectionByKeyDesc>()
                };
                if value.key_size != 0 && value.key.is_null() {
                    return Err(
                        "Direct3D 12 existing collection by key key pointer is null".to_owned()
                    );
                }
                let key = if value.key_size == 0 {
                    Vec::new()
                } else {
                    unsafe {
                        std::slice::from_raw_parts(value.key.cast::<u8>(), value.key_size as usize)
                    }
                    .to_vec()
                };
                md::StateSubobject::ExistingCollectionByKey {
                    key,
                    exports: read_exports(
                        value.num_exports,
                        value.exports,
                        "existing collection by key",
                    )?,
                }
            }
            value => {
                return Err(format!(
                    "Direct3D 12 state subobject type {value} is not supported"
                ));
            }
        };
        self.parsed[index] = Some(subobject);
        Ok(())
    }
}

pub fn from_windows(
    desc: &D3D12_STATE_OBJECT_DESC,
    resolve_root: &mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
    resolve_collection: &mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
    resolve_session: &mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
) -> Result<md::StateObjectDesc, String> {
    if desc.NumSubobjects != 0 && desc.pSubobjects.is_null() {
        return Err("Direct3D 12 state object subobject array is null".to_owned());
    }
    let mut context = ParseContext {
        resolve_root,
        resolve_collection,
        resolve_session,
        raw_nodes: Vec::new(),
        parsed: Vec::new(),
        index_by_pointer: BTreeMap::new(),
    };
    let mut roots = Vec::with_capacity(desc.NumSubobjects as usize);
    if desc.NumSubobjects != 0 {
        for index in 0..desc.NumSubobjects as usize {
            let pointer = unsafe { desc.pSubobjects.add(index) };
            let raw = unsafe { *pointer };
            context
                .index_by_pointer
                .insert(pointer as usize, index as u32);
            context.raw_nodes.push(RawNode {
                kind: raw.Type.0,
                desc: raw.pDesc,
            });
            context.parsed.push(None);
            roots.push(index as u32);
        }
    }
    let mut index = 0usize;
    while index < context.raw_nodes.len() {
        context.parse_node(index)?;
        index += 1;
    }
    Ok(md::StateObjectDesc {
        object_type: desc.Type.0 as u32,
        roots,
        subobjects: context
            .parsed
            .into_iter()
            .map(|value| value.expect("parsed state subobject"))
            .collect(),
    })
}

pub struct BuiltStateObject {
    desc: D3D12_STATE_OBJECT_DESC,
    _top: Vec<D3D12_STATE_SUBOBJECT>,
    _arena: Vec<Box<dyn Any>>,
}

impl BuiltStateObject {
    pub fn desc(&self) -> *const D3D12_STATE_OBJECT_DESC {
        std::ptr::from_ref(&self.desc)
    }

    pub fn build(
        model: &md::StateObjectDesc,
        resolve_root: &mut dyn FnMut(ObjectId) -> *mut c_void,
        resolve_collection: &mut dyn FnMut(ObjectId) -> *mut c_void,
        resolve_session: &mut dyn FnMut(ObjectId) -> *mut c_void,
    ) -> Result<Self, String> {
        let mut arena: Vec<Box<dyn Any>> = Vec::new();
        let mut top: Vec<D3D12_STATE_SUBOBJECT> =
            vec![D3D12_STATE_SUBOBJECT::default(); model.roots.len()];
        let top_pointer = top.as_mut_ptr();
        let mut node_pointers: Vec<*const D3D12_STATE_SUBOBJECT> =
            vec![std::ptr::null(); model.subobjects.len()];
        let mut root_positions = BTreeMap::new();
        for (position, root) in model.roots.iter().enumerate() {
            let index = *root as usize;
            if index >= model.subobjects.len() {
                return Err(format!(
                    "Direct3D 12 state object root {root} exceeds subobject count {}",
                    model.subobjects.len()
                ));
            }
            root_positions.entry(index).or_insert(position);
            node_pointers[index] = unsafe { top_pointer.add(position) };
        }
        for slot in &mut node_pointers {
            if slot.is_null() {
                let pointer = alloc(
                    &mut arena,
                    D3D12_STATE_SUBOBJECT {
                        Type: D3D12_STATE_SUBOBJECT_TYPE(0),
                        pDesc: std::ptr::null(),
                    },
                );
                *slot = pointer;
            }
        }
        let mut built: Vec<(D3D12_STATE_SUBOBJECT_TYPE, *const c_void)> =
            Vec::with_capacity(model.subobjects.len());
        for subobject in &model.subobjects {
            built.push(build_subobject(
                subobject,
                &model.subobjects,
                &node_pointers,
                &mut arena,
                resolve_root,
                resolve_collection,
                resolve_session,
            )?);
        }
        for (index, root) in model.roots.iter().enumerate() {
            let (kind, desc) = built[*root as usize];
            unsafe {
                *top_pointer.add(index) = D3D12_STATE_SUBOBJECT {
                    Type: kind,
                    pDesc: desc,
                };
            }
        }
        for (index, (kind, desc)) in built.iter().enumerate() {
            if root_positions.contains_key(&index) {
                continue;
            }
            unsafe {
                *(node_pointers[index] as *mut D3D12_STATE_SUBOBJECT) = D3D12_STATE_SUBOBJECT {
                    Type: *kind,
                    pDesc: *desc,
                };
            }
        }
        Ok(Self {
            desc: D3D12_STATE_OBJECT_DESC {
                Type: D3D12_STATE_OBJECT_TYPE(model.object_type as i32),
                NumSubobjects: model.roots.len() as u32,
                pSubobjects: top_pointer,
            },
            _top: top,
            _arena: arena,
        })
    }
}

fn alloc<T: 'static>(arena: &mut Vec<Box<dyn Any>>, value: T) -> *mut T {
    let boxed = Box::new(value);
    let pointer = (&*boxed) as *const T as *mut T;
    arena.push(boxed);
    pointer
}

fn alloc_wide(arena: &mut Vec<Box<dyn Any>>, value: &str) -> PCWSTR {
    let mut data = value.encode_utf16().collect::<Vec<u16>>();
    data.push(0);
    let pointer = data.as_ptr();
    let _ = alloc(arena, data);
    PCWSTR(pointer)
}

fn alloc_optional_wide(arena: &mut Vec<Box<dyn Any>>, value: Option<&String>) -> PCWSTR {
    value.map_or(PCWSTR(std::ptr::null()), |value| alloc_wide(arena, value))
}

fn alloc_cstr(arena: &mut Vec<Box<dyn Any>>, value: &str) -> *const u8 {
    let mut bytes = value.as_bytes().to_vec();
    bytes.push(0);
    let pointer = bytes.as_ptr();
    let _ = alloc(arena, bytes);
    pointer
}

fn alloc_linkage_elements(
    arena: &mut Vec<Box<dyn Any>>,
    elements: &[md::OutputLinkageElement],
) -> (
    *const crate::windows::agility::OutputLinkageElementDesc,
    u32,
) {
    let mut descs = Vec::with_capacity(elements.len());
    for element in elements {
        descs.push(crate::windows::agility::OutputLinkageElementDesc {
            semantic_name: alloc_cstr(arena, &element.semantic_name),
            semantic_index: element.semantic_index,
            start_component: element.start_component,
            component_count: element.component_count,
        });
    }
    let count = descs.len() as u32;
    let pointer = if descs.is_empty() {
        std::ptr::null()
    } else {
        let data = descs.into_boxed_slice();
        let pointer = data.as_ptr();
        arena.push(Box::new(data));
        pointer
    };
    (pointer, count)
}

fn alloc_bytes(arena: &mut Vec<Box<dyn Any>>, bytes: &[u8]) -> *const c_void {
    if bytes.is_empty() {
        return std::ptr::null();
    }
    let data = bytes.to_vec().into_boxed_slice();
    let pointer = data.as_ptr();
    arena.push(Box::new(data));
    pointer.cast()
}

fn alloc_exports(
    arena: &mut Vec<Box<dyn Any>>,
    exports: &[md::ShaderExport],
) -> (*const D3D12_EXPORT_DESC, u32) {
    let mut export_descs = Vec::with_capacity(exports.len());
    for export in exports {
        export_descs.push(D3D12_EXPORT_DESC {
            Name: alloc_wide(arena, &export.name),
            ExportToRename: alloc_optional_wide(arena, export.rename.as_ref()),
            Flags: D3D12_EXPORT_FLAGS(export.flags as i32),
        });
    }
    let count = export_descs.len() as u32;
    let pointer = if export_descs.is_empty() {
        std::ptr::null()
    } else {
        let data = export_descs.into_boxed_slice();
        let pointer = data.as_ptr();
        arena.push(Box::new(data));
        pointer
    };
    (pointer, count)
}

fn alloc_node_id(arena: &mut Vec<Box<dyn Any>>, id: &md::NodeId) -> *const D3D12_NODE_ID {
    let name = alloc_wide(arena, &id.name);
    alloc(
        arena,
        D3D12_NODE_ID {
            Name: name,
            ArrayIndex: id.array_index,
        },
    )
}

fn alloc_optional_node_id(
    arena: &mut Vec<Box<dyn Any>>,
    value: Option<&md::NodeId>,
) -> *const D3D12_NODE_ID {
    value.map_or(std::ptr::null(), |value| alloc_node_id(arena, value))
}

fn alloc_optional_u32(arena: &mut Vec<Box<dyn Any>>, value: Option<u32>) -> *const u32 {
    value.map_or(std::ptr::null(), |value| alloc(arena, value))
}

fn alloc_optional_bool(arena: &mut Vec<Box<dyn Any>>, value: Option<bool>) -> *const BOOL {
    value.map_or(std::ptr::null(), |value| alloc(arena, BOOL::from(value)))
}

fn alloc_optional_grid(arena: &mut Vec<Box<dyn Any>>, value: Option<[u32; 3]>) -> *const u32 {
    value.map_or(std::ptr::null(), |value| {
        let pointer = alloc(arena, value);
        pointer as *const u32
    })
}

struct OverrideFields {
    local_root_arguments_table_index: *const u32,
    program_entry: *const BOOL,
    new_name: *const D3D12_NODE_ID,
    share_input_of: *const D3D12_NODE_ID,
    num_output_overrides: u32,
    output_overrides: *const D3D12_NODE_OUTPUT_OVERRIDES,
}

fn build_override_fields(
    arena: &mut Vec<Box<dyn Any>>,
    overrides: &md::NodeOverrides,
) -> Result<OverrideFields, String> {
    let mut outputs = Vec::with_capacity(overrides.output_overrides.len());
    for output in &overrides.output_overrides {
        outputs.push(D3D12_NODE_OUTPUT_OVERRIDES {
            OutputIndex: output.output_index,
            pNewName: alloc_optional_node_id(arena, output.new_name.as_ref()),
            pAllowSparseNodes: alloc_optional_bool(arena, output.allow_sparse_nodes),
            pMaxRecords: alloc_optional_u32(arena, output.max_records),
            pMaxRecordsSharedWithOutputIndex: alloc_optional_u32(
                arena,
                output.max_records_shared_with_output_index,
            ),
        });
    }
    let num_output_overrides = outputs.len() as u32;
    let output_overrides = if outputs.is_empty() {
        std::ptr::null()
    } else {
        let data = outputs.into_boxed_slice();
        let pointer = data.as_ptr();
        arena.push(Box::new(data));
        pointer
    };
    Ok(OverrideFields {
        local_root_arguments_table_index: alloc_optional_u32(
            arena,
            overrides.local_root_arguments_table_index,
        ),
        program_entry: alloc_optional_bool(arena, overrides.program_entry),
        new_name: alloc_optional_node_id(arena, overrides.new_name.as_ref()),
        share_input_of: alloc_optional_node_id(arena, overrides.share_input_of.as_ref()),
        num_output_overrides,
        output_overrides,
    })
}

fn build_subobject(
    subobject: &md::StateSubobject,
    subobjects: &[md::StateSubobject],
    node_pointers: &[*const D3D12_STATE_SUBOBJECT],
    arena: &mut Vec<Box<dyn Any>>,
    resolve_root: &mut dyn FnMut(ObjectId) -> *mut c_void,
    resolve_collection: &mut dyn FnMut(ObjectId) -> *mut c_void,
    resolve_session: &mut dyn FnMut(ObjectId) -> *mut c_void,
) -> Result<(D3D12_STATE_SUBOBJECT_TYPE, *const c_void), String> {
    let entry = match subobject {
        md::StateSubobject::StateObjectConfig { flags } => {
            let value = alloc(
                arena,
                D3D12_STATE_OBJECT_CONFIG {
                    Flags: D3D12_STATE_OBJECT_FLAGS(*flags as i32),
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_STATE_OBJECT_CONFIG,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::GlobalRootSignature { root_signature } => {
            let raw = root_signature.map_or(std::ptr::null_mut(), &mut *resolve_root);
            let root = root_manually_dropped(raw)?;
            let value = alloc(
                arena,
                D3D12_GLOBAL_ROOT_SIGNATURE {
                    pGlobalRootSignature: root,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_GLOBAL_ROOT_SIGNATURE,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::LocalRootSignature { root_signature } => {
            let raw = root_signature.map_or(std::ptr::null_mut(), &mut *resolve_root);
            let root = root_manually_dropped(raw)?;
            let value = alloc(
                arena,
                D3D12_LOCAL_ROOT_SIGNATURE {
                    pLocalRootSignature: root,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_LOCAL_ROOT_SIGNATURE,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::DxilLibrary { library, exports } => {
            let bytecode = alloc_bytes(arena, library);
            let (exports_pointer, count) = alloc_exports(arena, exports);
            let value = alloc(
                arena,
                D3D12_DXIL_LIBRARY_DESC {
                    DXILLibrary: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: bytecode,
                        BytecodeLength: library.len(),
                    },
                    NumExports: count,
                    pExports: exports_pointer,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::ExistingCollection {
            collection,
            exports,
        } => {
            let raw = collection.map_or(std::ptr::null_mut(), &mut *resolve_collection);
            let collection = state_object_manually_dropped(raw)?;
            let (exports_pointer, count) = alloc_exports(arena, exports);
            let value = alloc(
                arena,
                D3D12_EXISTING_COLLECTION_DESC {
                    pExistingCollection: collection,
                    NumExports: count,
                    pExports: exports_pointer,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_EXISTING_COLLECTION,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::ExistingCollectionByKey { key, exports } => {
            let key_pointer = alloc_bytes(arena, key);
            let (exports_pointer, count) = alloc_exports(arena, exports);
            let value = alloc(
                arena,
                crate::windows::agility::ExistingCollectionByKeyDesc {
                    key: key_pointer,
                    key_size: key.len() as u32,
                    num_exports: count,
                    exports: exports_pointer,
                },
            );
            (D3D12_STATE_SUBOBJECT_TYPE(36), value.cast::<c_void>())
        }
        md::StateSubobject::SubobjectToExportsAssociation { subobject, exports } => {
            let target = *node_pointers.get(*subobject as usize).ok_or_else(|| {
                format!(
                    "Direct3D 12 association references subobject {subobject} of {}",
                    subobjects.len()
                )
            })?;
            let names = alloc_export_names(arena, exports);
            let value = alloc(
                arena,
                D3D12_SUBOBJECT_TO_EXPORTS_ASSOCIATION {
                    pSubobjectToAssociate: target,
                    NumExports: exports.len() as u32,
                    pExports: names.0,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_SUBOBJECT_TO_EXPORTS_ASSOCIATION,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::DxilSubobjectToExportsAssociation {
            subobject_name,
            exports,
        } => {
            let names = alloc_export_names(arena, exports);
            let subobject_name = alloc_wide(arena, subobject_name);
            let value = alloc(
                arena,
                D3D12_DXIL_SUBOBJECT_TO_EXPORTS_ASSOCIATION {
                    SubobjectToAssociate: subobject_name,
                    NumExports: exports.len() as u32,
                    pExports: names.0,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_DXIL_SUBOBJECT_TO_EXPORTS_ASSOCIATION,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::HitGroup {
            export_name,
            kind,
            any_hit,
            closest_hit,
            intersection,
        } => {
            let export = alloc_wide(arena, export_name);
            let any_hit = alloc_optional_wide(arena, any_hit.as_ref());
            let closest_hit = alloc_optional_wide(arena, closest_hit.as_ref());
            let intersection = alloc_optional_wide(arena, intersection.as_ref());
            let value = alloc(
                arena,
                D3D12_HIT_GROUP_DESC {
                    HitGroupExport: export,
                    Type: D3D12_HIT_GROUP_TYPE(*kind as i32),
                    AnyHitShaderImport: any_hit,
                    ClosestHitShaderImport: closest_hit,
                    IntersectionShaderImport: intersection,
                },
            );
            (D3D12_STATE_SUBOBJECT_TYPE_HIT_GROUP, value.cast::<c_void>())
        }
        md::StateSubobject::RaytracingShaderConfig {
            max_payload_size,
            max_attribute_size,
        } => {
            let value = alloc(
                arena,
                D3D12_RAYTRACING_SHADER_CONFIG {
                    MaxPayloadSizeInBytes: *max_payload_size,
                    MaxAttributeSizeInBytes: *max_attribute_size,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_SHADER_CONFIG,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::RaytracingPipelineConfig {
            max_trace_recursion_depth,
        } => {
            let value = alloc(
                arena,
                D3D12_RAYTRACING_PIPELINE_CONFIG {
                    MaxTraceRecursionDepth: *max_trace_recursion_depth,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_PIPELINE_CONFIG,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::RaytracingPipelineConfig1 {
            max_trace_recursion_depth,
            flags,
        } => {
            let value = alloc(
                arena,
                D3D12_RAYTRACING_PIPELINE_CONFIG1 {
                    MaxTraceRecursionDepth: *max_trace_recursion_depth,
                    Flags: D3D12_RAYTRACING_PIPELINE_FLAGS(*flags as i32),
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_PIPELINE_CONFIG1,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::NodeMask { node_mask } => {
            let value = alloc(
                arena,
                D3D12_NODE_MASK {
                    NodeMask: *node_mask,
                },
            );
            (D3D12_STATE_SUBOBJECT_TYPE_NODE_MASK, value.cast::<c_void>())
        }
        md::StateSubobject::Graphics(subobject) => build_graphics_subobject(arena, subobject)?,
        md::StateSubobject::Flags { flags } => {
            let value = alloc(arena, *flags);
            (
                D3D12_STATE_SUBOBJECT_TYPE_FLAGS,
                value.cast::<u32>().cast::<c_void>(),
            )
        }
        md::StateSubobject::GenericProgram {
            program_name,
            exports,
            subobjects: indices,
        } => {
            let mut pointers = Vec::with_capacity(indices.len());
            for index in indices {
                let pointer = *node_pointers.get(*index as usize).ok_or_else(|| {
                    format!(
                        "Direct3D 12 generic program references subobject {index} of {}",
                        subobjects.len()
                    )
                })?;
                pointers.push(pointer);
            }
            let subobject_count = pointers.len() as u32;
            let subobjects_pointer = if pointers.is_empty() {
                std::ptr::null()
            } else {
                let data = pointers.into_boxed_slice();
                let pointer = data.as_ptr();
                arena.push(Box::new(data));
                pointer
            };
            let names = alloc_export_names(arena, exports);
            let program = alloc_wide(arena, program_name);
            let value = alloc(
                arena,
                D3D12_GENERIC_PROGRAM_DESC {
                    ProgramName: program,
                    NumExports: exports.len() as u32,
                    pExports: names.0,
                    NumSubobjects: subobject_count,
                    ppSubobjects: subobjects_pointer,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_GENERIC_PROGRAM,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::WorkGraph {
            program_name,
            flags,
            entrypoints,
            nodes,
        } => {
            let mut entry_descs = Vec::with_capacity(entrypoints.len());
            for entrypoint in entrypoints {
                entry_descs.push(D3D12_NODE_ID {
                    Name: alloc_wide(arena, &entrypoint.name),
                    ArrayIndex: entrypoint.array_index,
                });
            }
            let entry_count = entry_descs.len() as u32;
            let entries_pointer = if entry_descs.is_empty() {
                std::ptr::null()
            } else {
                let data = entry_descs.into_boxed_slice();
                let pointer = data.as_ptr();
                arena.push(Box::new(data));
                pointer
            };
            let mut node_descs = Vec::with_capacity(nodes.len());
            for node in nodes {
                let fields = build_override_fields(arena, &node.overrides)?;
                let shader = match node.overrides_type {
                    0 => D3D12_SHADER_NODE {
                        Shader: alloc_wide(arena, &node.shader),
                        OverridesType: D3D12_NODE_OVERRIDES_TYPE(0),
                        Anonymous: D3D12_SHADER_NODE_0 {
                            pBroadcastingLaunchOverrides: std::ptr::null(),
                        },
                    },
                    1 => {
                        let dispatch_grid =
                            alloc_optional_grid(arena, node.overrides.dispatch_grid);
                        let max_dispatch_grid =
                            alloc_optional_grid(arena, node.overrides.max_dispatch_grid);
                        let pointer = alloc(
                            arena,
                            D3D12_BROADCASTING_LAUNCH_OVERRIDES {
                                pLocalRootArgumentsTableIndex: fields
                                    .local_root_arguments_table_index,
                                pProgramEntry: fields.program_entry,
                                pNewName: fields.new_name,
                                pShareInputOf: fields.share_input_of,
                                pDispatchGrid: dispatch_grid,
                                pMaxDispatchGrid: max_dispatch_grid,
                                NumOutputOverrides: fields.num_output_overrides,
                                pOutputOverrides: fields.output_overrides,
                            },
                        );
                        D3D12_SHADER_NODE {
                            Shader: alloc_wide(arena, &node.shader),
                            OverridesType: D3D12_NODE_OVERRIDES_TYPE(1),
                            Anonymous: D3D12_SHADER_NODE_0 {
                                pBroadcastingLaunchOverrides: pointer,
                            },
                        }
                    }
                    2 => {
                        let pointer = alloc(
                            arena,
                            D3D12_COALESCING_LAUNCH_OVERRIDES {
                                pLocalRootArgumentsTableIndex: fields
                                    .local_root_arguments_table_index,
                                pProgramEntry: fields.program_entry,
                                pNewName: fields.new_name,
                                pShareInputOf: fields.share_input_of,
                                NumOutputOverrides: fields.num_output_overrides,
                                pOutputOverrides: fields.output_overrides,
                            },
                        );
                        D3D12_SHADER_NODE {
                            Shader: alloc_wide(arena, &node.shader),
                            OverridesType: D3D12_NODE_OVERRIDES_TYPE(2),
                            Anonymous: D3D12_SHADER_NODE_0 {
                                pCoalescingLaunchOverrides: pointer,
                            },
                        }
                    }
                    3 => {
                        let pointer = alloc(
                            arena,
                            D3D12_THREAD_LAUNCH_OVERRIDES {
                                pLocalRootArgumentsTableIndex: fields
                                    .local_root_arguments_table_index,
                                pProgramEntry: fields.program_entry,
                                pNewName: fields.new_name,
                                pShareInputOf: fields.share_input_of,
                                NumOutputOverrides: fields.num_output_overrides,
                                pOutputOverrides: fields.output_overrides,
                            },
                        );
                        D3D12_SHADER_NODE {
                            Shader: alloc_wide(arena, &node.shader),
                            OverridesType: D3D12_NODE_OVERRIDES_TYPE(3),
                            Anonymous: D3D12_SHADER_NODE_0 {
                                pThreadLaunchOverrides: pointer,
                            },
                        }
                    }
                    4 => {
                        let pointer = alloc(
                            arena,
                            D3D12_COMMON_COMPUTE_NODE_OVERRIDES {
                                pLocalRootArgumentsTableIndex: fields
                                    .local_root_arguments_table_index,
                                pProgramEntry: fields.program_entry,
                                pNewName: fields.new_name,
                                pShareInputOf: fields.share_input_of,
                                NumOutputOverrides: fields.num_output_overrides,
                                pOutputOverrides: fields.output_overrides,
                            },
                        );
                        D3D12_SHADER_NODE {
                            Shader: alloc_wide(arena, &node.shader),
                            OverridesType: D3D12_NODE_OVERRIDES_TYPE(4),
                            Anonymous: D3D12_SHADER_NODE_0 {
                                pCommonComputeNodeOverrides: pointer,
                            },
                        }
                    }
                    value => {
                        return Err(format!(
                            "Direct3D 12 node override type {value} is not supported"
                        ));
                    }
                };
                let desc = D3D12_NODE {
                    NodeType: D3D12_NODE_TYPE(node.node_type as i32),
                    Anonymous: D3D12_NODE_0 { Shader: shader },
                };
                node_descs.push(desc);
            }
            let node_count = node_descs.len() as u32;
            let nodes_pointer = if node_descs.is_empty() {
                std::ptr::null()
            } else {
                let data = node_descs.into_boxed_slice();
                let pointer = data.as_ptr();
                arena.push(Box::new(data));
                pointer
            };
            let program = alloc_wide(arena, program_name);
            let value = alloc(
                arena,
                D3D12_WORK_GRAPH_DESC {
                    ProgramName: program,
                    Flags: D3D12_WORK_GRAPH_FLAGS(*flags as i32),
                    NumEntrypoints: entry_count,
                    pEntrypoints: entries_pointer,
                    NumExplicitlyDefinedNodes: node_count,
                    pExplicitlyDefinedNodes: nodes_pointer,
                },
            );
            (
                D3D12_STATE_SUBOBJECT_TYPE_WORK_GRAPH,
                value.cast::<c_void>(),
            )
        }
        md::StateSubobject::Psdb { session, flags } => {
            let session = session.map_or(std::ptr::null_mut(), &mut *resolve_session);
            let value = alloc(
                arena,
                crate::windows::agility::ShaderCacheSessionSubobjectDesc {
                    session,
                    flags: *flags,
                },
            );
            (D3D12_STATE_SUBOBJECT_TYPE(43), value.cast::<c_void>())
        }
        md::StateSubobject::GlobalSerializedRootSignature { blob }
        | md::StateSubobject::LocalSerializedRootSignature { blob } => {
            let blob_pointer = alloc_bytes(arena, blob);
            let value = alloc(
                arena,
                crate::windows::agility::SerializedRootSignature {
                    blob: blob_pointer,
                    size_in_bytes: blob.len(),
                },
            );
            let kind = if matches!(
                subobject,
                md::StateSubobject::GlobalSerializedRootSignature { .. }
            ) {
                31
            } else {
                32
            };
            (D3D12_STATE_SUBOBJECT_TYPE(kind), value.cast::<c_void>())
        }
        md::StateSubobject::PartialGraphicsProgram {
            program_name,
            exports,
            subobjects: indices,
            program_type,
        } => {
            let mut pointers = Vec::with_capacity(indices.len());
            for index in indices {
                let pointer = *node_pointers.get(*index as usize).ok_or_else(|| {
                    format!(
                        "Direct3D 12 partial graphics program references subobject {index} of {}",
                        subobjects.len()
                    )
                })?;
                pointers.push(pointer.cast::<c_void>());
            }
            let subobject_count = pointers.len() as u32;
            let subobjects_pointer = if pointers.is_empty() {
                std::ptr::null()
            } else {
                let data = pointers.into_boxed_slice();
                let pointer = data.as_ptr();
                arena.push(Box::new(data));
                pointer
            };
            let names = alloc_export_names(arena, exports);
            let program_name_pointer = alloc_wide(arena, program_name).0;
            let value = alloc(
                arena,
                crate::windows::agility::PartialGraphicsProgramDesc {
                    program_name: program_name_pointer,
                    num_exports: exports.len() as u32,
                    exports: names.0.cast::<*const u16>(),
                    num_subobjects: subobject_count,
                    subobjects: subobjects_pointer,
                    program_type: *program_type as i32,
                },
            );
            (D3D12_STATE_SUBOBJECT_TYPE(37), value.cast::<c_void>())
        }
        md::StateSubobject::OutputLinkageSignature { elements }
        | md::StateSubobject::PrerasterizationOutputLinkageSignature { elements } => {
            let (pointer, count) = alloc_linkage_elements(arena, elements);
            let value = alloc(
                arena,
                crate::windows::agility::OutputLinkageSignatureDesc {
                    elements: pointer,
                    num_elements: count,
                },
            );
            let kind = if matches!(subobject, md::StateSubobject::OutputLinkageSignature { .. }) {
                38
            } else {
                39
            };
            (D3D12_STATE_SUBOBJECT_TYPE(kind), value.cast::<c_void>())
        }
        md::StateSubobject::PrerasterizationShadersPartialProgramFields {
            exclude_ps,
            late_link_input_layout_subobject,
        } => {
            let value = alloc(
                arena,
                crate::windows::agility::PrerasterizationShadersPartialProgramFieldsDesc {
                    exclude_ps: i32::from(*exclude_ps),
                    late_link_input_layout_subobject: i32::from(*late_link_input_layout_subobject),
                },
            );
            (D3D12_STATE_SUBOBJECT_TYPE(40), value.cast::<c_void>())
        }
        md::StateSubobject::PixelShaderPartialProgramFields {
            line_rasterization_mode,
            forced_sample_count,
            alpha_to_coverage_enable,
            dual_source_blend_enable,
            late_link_rasterizer_subobject,
            late_link_blend_subobject,
            late_link_sample_mask_subobject,
            late_link_sample_desc_subobject,
            late_link_depth_stencil_format_subobject,
            late_link_render_target_format_subobject,
            late_link_depth_stencil_subobject,
        } => {
            let value = alloc(
                arena,
                crate::windows::agility::PixelShaderPartialProgramFieldsDesc {
                    line_rasterization_mode: *line_rasterization_mode as i32,
                    forced_sample_count: *forced_sample_count,
                    alpha_to_coverage_enable: i32::from(*alpha_to_coverage_enable),
                    dual_source_blend_enable: i32::from(*dual_source_blend_enable),
                    late_link_rasterizer_subobject: i32::from(*late_link_rasterizer_subobject),
                    late_link_blend_subobject: i32::from(*late_link_blend_subobject),
                    late_link_sample_mask_subobject: i32::from(*late_link_sample_mask_subobject),
                    late_link_sample_desc_subobject: i32::from(*late_link_sample_desc_subobject),
                    late_link_depth_stencil_format_subobject: i32::from(
                        *late_link_depth_stencil_format_subobject,
                    ),
                    late_link_render_target_format_subobject: i32::from(
                        *late_link_render_target_format_subobject,
                    ),
                    late_link_depth_stencil_subobject: i32::from(
                        *late_link_depth_stencil_subobject,
                    ),
                },
            );
            (D3D12_STATE_SUBOBJECT_TYPE(41), value.cast::<c_void>())
        }
        md::StateSubobject::MlirProgram {
            program_name,
            bytecode,
        } => {
            let program_name_pointer = alloc_wide(arena, program_name).0;
            let bytecode_pointer = alloc_bytes(arena, bytecode);
            let value = alloc(
                arena,
                crate::windows::agility::MlirProgramDesc {
                    program_name: program_name_pointer,
                    bytecode: bytecode_pointer,
                    bytecode_size_in_bytes: bytecode.len(),
                },
            );
            (D3D12_STATE_SUBOBJECT_TYPE(42), value.cast::<c_void>())
        }
    };
    Ok((entry.0, entry.1.cast_const()))
}

fn build_graphics_subobject(
    arena: &mut Vec<Box<dyn Any>>,
    subobject: &md::PipelineSubobject,
) -> Result<(D3D12_STATE_SUBOBJECT_TYPE, *mut c_void), String> {
    let type_code = subobject.state_object_type().ok_or_else(|| {
        format!(
            "Direct3D 12 pipeline subobject {} cannot be used in a state object",
            subobject.code()
        )
    })?;
    let pointer: *mut c_void = match subobject {
        md::PipelineSubobject::StreamOutput(output) => {
            let mut declarations = Vec::with_capacity(output.entries.len());
            for entry in &output.entries {
                declarations.push(D3D12_SO_DECLARATION_ENTRY {
                    Stream: entry.stream,
                    SemanticName: windows::core::PCSTR(alloc_cstr(arena, &entry.semantic_name)),
                    SemanticIndex: entry.semantic_index,
                    StartComponent: entry.start_component as u8,
                    ComponentCount: entry.component_count as u8,
                    OutputSlot: entry.output_slot as u8,
                });
            }
            let entry_count = declarations.len() as u32;
            let entry_pointer = if declarations.is_empty() {
                std::ptr::null()
            } else {
                let data = declarations.into_boxed_slice();
                let right = data.as_ptr();
                arena.push(Box::new(data));
                right
            };
            let strides = output.buffer_strides.clone();
            let stride_count = strides.len() as u32;
            let stride_pointer = if strides.is_empty() {
                std::ptr::null()
            } else {
                let data = strides.into_boxed_slice();
                let right = data.as_ptr();
                arena.push(Box::new(data));
                right
            };
            alloc(
                arena,
                D3D12_STREAM_OUTPUT_DESC {
                    pSODeclaration: entry_pointer,
                    NumEntries: entry_count,
                    pBufferStrides: stride_pointer,
                    NumStrides: stride_count,
                    RasterizedStream: output.rasterized_stream,
                },
            )
            .cast::<c_void>()
        }
        md::PipelineSubobject::Blend(blend) => {
            alloc(arena, pipeline::blend_to_windows(blend)).cast::<c_void>()
        }
        md::PipelineSubobject::SampleMask(mask) => {
            alloc(arena, D3D12_SAMPLE_MASK { SampleMask: *mask }).cast::<c_void>()
        }
        md::PipelineSubobject::Rasterizer(rasterizer) => {
            alloc(arena, pipeline::rasterizer_to_windows(rasterizer)).cast::<c_void>()
        }
        md::PipelineSubobject::DepthStencil(state) => {
            alloc(arena, pipeline::depth_stencil_to_windows(state)).cast::<c_void>()
        }
        md::PipelineSubobject::InputLayout(elements) => {
            let mut converted = Vec::with_capacity(elements.len());
            for element in elements {
                converted.push(D3D12_INPUT_ELEMENT_DESC {
                    SemanticName: windows::core::PCSTR(alloc_cstr(arena, &element.semantic_name)),
                    SemanticIndex: element.semantic_index,
                    Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(
                        element.format as i32,
                    ),
                    InputSlot: element.input_slot,
                    AlignedByteOffset: element.aligned_byte_offset,
                    InputSlotClass: D3D12_INPUT_CLASSIFICATION(element.input_slot_class as i32),
                    InstanceDataStepRate: element.instance_data_step_rate,
                });
            }
            let count = converted.len() as u32;
            let pointer = if converted.is_empty() {
                std::ptr::null()
            } else {
                let data = converted.into_boxed_slice();
                let right = data.as_ptr();
                arena.push(Box::new(data));
                right
            };
            alloc(
                arena,
                D3D12_INPUT_LAYOUT_DESC {
                    pInputElementDescs: pointer,
                    NumElements: count,
                },
            )
            .cast::<c_void>()
        }
        md::PipelineSubobject::IbStripCutValue(value) => {
            alloc(arena, D3D12_INDEX_BUFFER_STRIP_CUT_VALUE(*value as i32)).cast::<c_void>()
        }
        md::PipelineSubobject::PrimitiveTopology(value) => {
            alloc(arena, D3D12_PRIMITIVE_TOPOLOGY_TYPE(*value as i32)).cast::<c_void>()
        }
        md::PipelineSubobject::RenderTargetFormats {
            num_render_targets,
            formats,
        } => {
            let mut values = [windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(0); 8];
            for (target, format) in values.iter_mut().zip(formats.iter()) {
                *target = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(*format as i32);
            }
            alloc(
                arena,
                D3D12_RT_FORMAT_ARRAY {
                    RTFormats: values,
                    NumRenderTargets: *num_render_targets,
                },
            )
            .cast::<c_void>()
        }
        md::PipelineSubobject::DepthStencilFormat(format) => alloc(
            arena,
            D3D12_DEPTH_STENCIL_FORMAT {
                DepthStencilFormat: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(
                    *format as i32,
                ),
            },
        )
        .cast::<c_void>(),
        md::PipelineSubobject::SampleDesc { count, quality } => alloc(
            arena,
            DXGI_SAMPLE_DESC {
                Count: *count,
                Quality: *quality,
            },
        )
        .cast::<c_void>(),
        md::PipelineSubobject::DepthStencil1(state) => {
            alloc(arena, pipeline::depth_stencil_to_windows1(state)).cast::<c_void>()
        }
        md::PipelineSubobject::ViewInstancing { locations, flags } => {
            let mut converted = Vec::with_capacity(locations.len());
            for location in locations {
                converted.push(D3D12_VIEW_INSTANCE_LOCATION {
                    ViewportArrayIndex: location.viewport_array_index,
                    RenderTargetArrayIndex: location.render_target_array_index,
                });
            }
            let count = converted.len() as u32;
            let locations_pointer = if converted.is_empty() {
                std::ptr::null()
            } else {
                let data = converted.into_boxed_slice();
                let right = data.as_ptr();
                arena.push(Box::new(data));
                right
            };
            alloc(
                arena,
                D3D12_VIEW_INSTANCING_DESC {
                    ViewInstanceCount: count,
                    pViewInstanceLocations: locations_pointer,
                    Flags: D3D12_VIEW_INSTANCING_FLAGS(*flags as i32),
                },
            )
            .cast::<c_void>()
        }
        md::PipelineSubobject::DepthStencil2(state) => {
            alloc(arena, pipeline::depth_stencil_to_windows2(state)).cast::<c_void>()
        }
        _ => unreachable!("state_object_type matched a pipeline-only subobject"),
    };
    Ok((D3D12_STATE_SUBOBJECT_TYPE(type_code as i32), pointer))
}

fn alloc_export_names(arena: &mut Vec<Box<dyn Any>>, names: &[String]) -> (*const PCWSTR, usize) {
    let mut pointers = Vec::with_capacity(names.len());
    for name in names {
        pointers.push(alloc_wide(arena, name));
    }
    let pointer = if pointers.is_empty() {
        std::ptr::null()
    } else {
        let data = pointers.into_boxed_slice();
        let pointer = data.as_ptr();
        arena.push(Box::new(data));
        pointer
    };
    (pointer, names.len())
}

fn root_manually_dropped(
    raw: *mut c_void,
) -> Result<ManuallyDrop<Option<ID3D12RootSignature>>, String> {
    if raw.is_null() {
        Ok(ManuallyDrop::new(None))
    } else {
        Ok(ManuallyDrop::new(Some(unsafe {
            ID3D12RootSignature::from_raw(raw)
        })))
    }
}

fn state_object_manually_dropped(
    raw: *mut c_void,
) -> Result<ManuallyDrop<Option<ID3D12StateObject>>, String> {
    if raw.is_null() {
        Ok(ManuallyDrop::new(None))
    } else {
        Ok(ManuallyDrop::new(Some(unsafe {
            ID3D12StateObject::from_raw(raw)
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_collection_by_key_builds_and_parses() {
        let desc = md::StateObjectDesc {
            object_type: 2,
            roots: vec![0],
            subobjects: vec![md::StateSubobject::ExistingCollectionByKey {
                key: b"collection.key".to_vec(),
                exports: vec![md::ShaderExport {
                    name: "VSMain".to_owned(),
                    rename: Some("OldVSMain".to_owned()),
                    flags: 1,
                }],
            }],
        };
        let mut resolve_root = |_: ObjectId| std::ptr::null_mut();
        let mut resolve_collection = |_: ObjectId| std::ptr::null_mut();
        let mut resolve_session = |_: ObjectId| std::ptr::null_mut();
        let built = BuiltStateObject::build(
            &desc,
            &mut resolve_root,
            &mut resolve_collection,
            &mut resolve_session,
        )
        .unwrap();
        let raw_desc = unsafe { &*built.desc() };
        assert_eq!(raw_desc.NumSubobjects, 1);
        let raw_subobject = unsafe { *raw_desc.pSubobjects };
        assert_eq!(raw_subobject.Type, D3D12_STATE_SUBOBJECT_TYPE(36));
        let value = unsafe {
            &*raw_subobject
                .pDesc
                .cast::<crate::windows::agility::ExistingCollectionByKeyDesc>()
        };
        assert_eq!(value.key_size, 14);
        assert_eq!(value.num_exports, 1);
        let mut resolve_root = |_: *mut c_void| Ok(None);
        let mut resolve_collection = |_: *mut c_void| Ok(None);
        let mut resolve_session = |_: *mut c_void| Ok(None);
        let parsed = from_windows(
            raw_desc,
            &mut resolve_root,
            &mut resolve_collection,
            &mut resolve_session,
        )
        .unwrap();
        assert_eq!(parsed, desc);
    }
}
