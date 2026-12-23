use godray_core::ObjectId;
use godray_model::direct3d as md;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_SIGNATURE_DESC, D3D12_INDIRECT_ARGUMENT_DESC, D3D12_INDIRECT_ARGUMENT_DESC_0,
    D3D12_INDIRECT_ARGUMENT_DESC_0_0, D3D12_INDIRECT_ARGUMENT_DESC_0_1,
    D3D12_INDIRECT_ARGUMENT_DESC_0_2, D3D12_INDIRECT_ARGUMENT_DESC_0_3,
    D3D12_INDIRECT_ARGUMENT_DESC_0_4, D3D12_INDIRECT_ARGUMENT_DESC_0_5,
    D3D12_INDIRECT_ARGUMENT_TYPE, D3D12_INDIRECT_ARGUMENT_TYPE_CONSTANT,
    D3D12_INDIRECT_ARGUMENT_TYPE_CONSTANT_BUFFER_VIEW, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH,
    D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_RAYS,
    D3D12_INDIRECT_ARGUMENT_TYPE_DRAW, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED,
    D3D12_INDIRECT_ARGUMENT_TYPE_INCREMENTING_CONSTANT,
    D3D12_INDIRECT_ARGUMENT_TYPE_INDEX_BUFFER_VIEW,
    D3D12_INDIRECT_ARGUMENT_TYPE_SHADER_RESOURCE_VIEW,
    D3D12_INDIRECT_ARGUMENT_TYPE_UNORDERED_ACCESS_VIEW,
    D3D12_INDIRECT_ARGUMENT_TYPE_VERTEX_BUFFER_VIEW,
};

pub fn from_windows(
    desc: &D3D12_COMMAND_SIGNATURE_DESC,
    resolve_root: &mut dyn FnMut(*mut std::ffi::c_void) -> Result<Option<ObjectId>, String>,
    root_pointer: *mut std::ffi::c_void,
) -> Result<md::CommandSignature, String> {
    if desc.NumArgumentDescs != 0 && desc.pArgumentDescs.is_null() {
        return Err("Direct3D 12 command signature has a null argument array".to_owned());
    }
    let raw = if desc.NumArgumentDescs == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(desc.pArgumentDescs, desc.NumArgumentDescs as usize) }
    };
    let mut arguments = Vec::with_capacity(raw.len());
    for argument in raw {
        let value = if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_DRAW {
            md::IndirectArgument::Draw
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED {
            md::IndirectArgument::DrawIndexed
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH {
            md::IndirectArgument::Dispatch
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_VERTEX_BUFFER_VIEW {
            md::IndirectArgument::VertexBuffer {
                slot: unsafe { argument.Anonymous.VertexBuffer.Slot },
            }
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_INDEX_BUFFER_VIEW {
            md::IndirectArgument::IndexBuffer
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_CONSTANT {
            let value = unsafe { argument.Anonymous.Constant };
            md::IndirectArgument::Constant {
                root_parameter: value.RootParameterIndex,
                destination_offset: value.DestOffsetIn32BitValues,
                count: value.Num32BitValuesToSet,
            }
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_CONSTANT_BUFFER_VIEW {
            md::IndirectArgument::ConstantBufferView {
                root_parameter: unsafe { argument.Anonymous.ConstantBufferView.RootParameterIndex },
            }
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_SHADER_RESOURCE_VIEW {
            md::IndirectArgument::ShaderResourceView {
                root_parameter: unsafe { argument.Anonymous.ShaderResourceView.RootParameterIndex },
            }
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_UNORDERED_ACCESS_VIEW {
            md::IndirectArgument::UnorderedAccessView {
                root_parameter: unsafe {
                    argument.Anonymous.UnorderedAccessView.RootParameterIndex
                },
            }
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_RAYS {
            md::IndirectArgument::DispatchRays
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH {
            md::IndirectArgument::DispatchMesh
        } else if argument.Type == D3D12_INDIRECT_ARGUMENT_TYPE_INCREMENTING_CONSTANT {
            let value = unsafe { argument.Anonymous.IncrementingConstant };
            md::IndirectArgument::IncrementingConstant {
                root_parameter: value.RootParameterIndex,
                destination_offset: value.DestOffsetIn32BitValues,
            }
        } else {
            return Err(format!(
                "the captured program created a Direct3D 12 command signature with unsupported argument type {}",
                argument.Type.0
            ));
        };
        arguments.push(value);
    }
    let root_signature = resolve_root(root_pointer)?;
    Ok(md::CommandSignature {
        root_signature,
        byte_stride: desc.ByteStride,
        node_mask: desc.NodeMask,
        arguments,
    })
}

pub struct BuiltCommandSignature {
    pub desc: D3D12_COMMAND_SIGNATURE_DESC,
    _arguments: Vec<D3D12_INDIRECT_ARGUMENT_DESC>,
}

impl BuiltCommandSignature {
    pub fn build(signature: &md::CommandSignature) -> Self {
        let mut arguments = Vec::with_capacity(signature.arguments.len());
        for argument in &signature.arguments {
            let mut desc = D3D12_INDIRECT_ARGUMENT_DESC {
                Type: D3D12_INDIRECT_ARGUMENT_TYPE(argument.code() as i32),
                ..Default::default()
            };
            desc.Anonymous = match *argument {
                md::IndirectArgument::VertexBuffer { slot } => D3D12_INDIRECT_ARGUMENT_DESC_0 {
                    VertexBuffer: D3D12_INDIRECT_ARGUMENT_DESC_0_0 { Slot: slot },
                },
                md::IndirectArgument::Constant {
                    root_parameter,
                    destination_offset,
                    count,
                } => D3D12_INDIRECT_ARGUMENT_DESC_0 {
                    Constant: D3D12_INDIRECT_ARGUMENT_DESC_0_1 {
                        RootParameterIndex: root_parameter,
                        DestOffsetIn32BitValues: destination_offset,
                        Num32BitValuesToSet: count,
                    },
                },
                md::IndirectArgument::ConstantBufferView { root_parameter } => {
                    D3D12_INDIRECT_ARGUMENT_DESC_0 {
                        ConstantBufferView: D3D12_INDIRECT_ARGUMENT_DESC_0_2 {
                            RootParameterIndex: root_parameter,
                        },
                    }
                }
                md::IndirectArgument::ShaderResourceView { root_parameter } => {
                    D3D12_INDIRECT_ARGUMENT_DESC_0 {
                        ShaderResourceView: D3D12_INDIRECT_ARGUMENT_DESC_0_3 {
                            RootParameterIndex: root_parameter,
                        },
                    }
                }
                md::IndirectArgument::UnorderedAccessView { root_parameter } => {
                    D3D12_INDIRECT_ARGUMENT_DESC_0 {
                        UnorderedAccessView: D3D12_INDIRECT_ARGUMENT_DESC_0_4 {
                            RootParameterIndex: root_parameter,
                        },
                    }
                }
                md::IndirectArgument::IncrementingConstant {
                    root_parameter,
                    destination_offset,
                } => D3D12_INDIRECT_ARGUMENT_DESC_0 {
                    IncrementingConstant: D3D12_INDIRECT_ARGUMENT_DESC_0_5 {
                        RootParameterIndex: root_parameter,
                        DestOffsetIn32BitValues: destination_offset,
                    },
                },
                _ => Default::default(),
            };
            arguments.push(desc);
        }
        let count = arguments.len() as u32;
        let pointer = if arguments.is_empty() {
            std::ptr::null()
        } else {
            arguments.as_ptr()
        };
        Self {
            desc: D3D12_COMMAND_SIGNATURE_DESC {
                ByteStride: signature.byte_stride,
                NumArgumentDescs: count,
                pArgumentDescs: pointer,
                NodeMask: signature.node_mask,
            },
            _arguments: arguments,
        }
    }
}
