use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_direct3d::windows::root_signature::{
    RootDescriptorKind, RootParameterBody, RootSignatureDesc,
};
use lampas_model::direct3d as md;

use super::state::RootArgument;

pub(crate) const STATE_OBJECT_FLAG_WORK_GRAPHS_USE_GRAPHICS_STATE: u32 = 0x40;

#[derive(Clone, Debug)]
pub(crate) enum RootArgumentValue {
    Constants(Vec<u32>),
    Table(md::DescriptorRef),
    Buffer {
        kind: md::RootBufferViewKind,
        resource: ObjectId,
        offset: u64,
    },
}

pub(crate) struct BindingScope<'a> {
    pub(crate) signature: &'a RootSignatureDesc,
    pub(crate) argument: &'a dyn Fn(usize) -> Option<RootArgumentValue>,
    pub(crate) label: &'a str,
}

pub(crate) fn program_identifier_bytes(identifier: &md::ProgramIdentifier) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(32);
    for word in identifier.opaque_data {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

pub(crate) fn root_argument_slot(
    arguments: &BTreeMap<u32, RootArgument>,
) -> impl Fn(usize) -> Option<RootArgumentValue> + '_ {
    move |index| match arguments.get(&(index as u32)) {
        Some(RootArgument::Constants { values }) => {
            Some(RootArgumentValue::Constants(values.clone()))
        }
        Some(RootArgument::Table { base }) => Some(RootArgumentValue::Table(*base)),
        Some(RootArgument::Buffer {
            kind,
            resource,
            offset,
        }) => Some(RootArgumentValue::Buffer {
            kind: *kind,
            resource: *resource,
            offset: *offset,
        }),
        None => None,
    }
}

pub(crate) fn gpu_handle_reference(capture: &Capture, ptr: u64) -> Option<md::DescriptorRef> {
    for (heap, desc) in &capture.descriptor_heaps {
        if desc.increment == 0 || ptr < desc.gpu_start {
            continue;
        }
        let offset = ptr - desc.gpu_start;
        if !offset.is_multiple_of(u64::from(desc.increment)) {
            continue;
        }
        let index = offset / u64::from(desc.increment);
        if index < u64::from(desc.num_descriptors) {
            return Some(md::DescriptorRef {
                heap: *heap,
                index: index as u32,
            });
        }
    }
    None
}

pub(crate) fn gpu_address_buffer(capture: &Capture, address: u64) -> Option<(ObjectId, u64)> {
    for (resource, base) in &capture.buffer_addresses {
        if address < *base {
            continue;
        }
        let size = match &capture.resources.get(resource)?.resource.kind {
            md::ResourceKind::Buffer { size } => *size,
            md::ResourceKind::Texture(_) => continue,
        };
        let offset = address - base;
        if offset < size.max(1) {
            return Some((*resource, offset));
        }
    }
    None
}

fn root_parameter_record_bytes(body: &RootParameterBody) -> u64 {
    match body {
        RootParameterBody::Constants { count, .. } => u64::from(*count) * 4,
        _ => 8,
    }
}

pub(crate) fn local_record_offsets(desc: &RootSignatureDesc) -> Vec<u64> {
    let mut offsets = Vec::with_capacity(desc.parameters.len());
    let mut cursor = 0u64;
    for parameter in &desc.parameters {
        offsets.push(cursor);
        cursor = cursor.saturating_add(root_parameter_record_bytes(&parameter.body));
    }
    offsets
}

pub(crate) fn local_record_footprint(desc: &RootSignatureDesc) -> u64 {
    desc.parameters
        .iter()
        .map(|parameter| root_parameter_record_bytes(&parameter.body))
        .fold(0u64, u64::saturating_add)
}

pub(crate) fn local_record_argument(
    capture: &Capture,
    desc: &RootSignatureDesc,
    offsets: &[u64],
    bytes: &[u8],
    index: usize,
) -> Option<RootArgumentValue> {
    let body = &desc.parameters.get(index)?.body;
    let cursor = usize::try_from(*offsets.get(index)?).ok()?;
    match body {
        RootParameterBody::Constants { count, .. } => {
            let count = usize::try_from(*count).ok()?;
            let end = cursor.checked_add(count.checked_mul(4)?)?;
            let slice = bytes.get(cursor..end)?;
            let mut words = Vec::with_capacity(count);
            for chunk in slice.as_chunks::<4>().0 {
                words.push(u32::from_le_bytes(*chunk));
            }
            Some(RootArgumentValue::Constants(words))
        }
        RootParameterBody::DescriptorTable { .. } => {
            let end = cursor.checked_add(8)?;
            let handle: [u8; 8] = bytes.get(cursor..end)?.try_into().ok()?;
            let address = u64::from_le_bytes(handle);
            gpu_handle_reference(capture, address).map(RootArgumentValue::Table)
        }
        RootParameterBody::Descriptor { kind, .. } => {
            let end = cursor.checked_add(8)?;
            let handle: [u8; 8] = bytes.get(cursor..end)?.try_into().ok()?;
            let address = u64::from_le_bytes(handle);
            let kind = match kind {
                RootDescriptorKind::Cbv => md::RootBufferViewKind::ConstantBuffer,
                RootDescriptorKind::Srv => md::RootBufferViewKind::ShaderResource,
                RootDescriptorKind::Uav => md::RootBufferViewKind::UnorderedAccess,
            };
            gpu_address_buffer(capture, address).map(|(resource, offset)| {
                RootArgumentValue::Buffer {
                    kind,
                    resource,
                    offset,
                }
            })
        }
    }
}
