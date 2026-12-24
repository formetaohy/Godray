use godray_shader::BindingKind;
use godray_shader::access::{AccessSet, BindingClass};

use crate::BindingAccess;

pub fn binding_class(kind: BindingKind) -> Option<BindingClass> {
    Some(match kind {
        BindingKind::UniformBuffer => BindingClass::ConstantBuffer,
        BindingKind::StorageBuffer { read_only: false }
        | BindingKind::StorageImage { read_only: false }
        | BindingKind::Tensor { read_only: false } => BindingClass::UnorderedAccess,
        BindingKind::StorageBuffer { read_only: true }
        | BindingKind::StorageImage { read_only: true }
        | BindingKind::SampledImage { .. }
        | BindingKind::InputAttachment
        | BindingKind::AccelerationStructure
        | BindingKind::Tensor { read_only: true }
        | BindingKind::Sampler { .. } => BindingClass::ShaderResource,
    })
}

pub fn binding_access(
    access: &AccessSet,
    kind: BindingKind,
    space: u32,
    binding: u32,
) -> Option<BindingAccess> {
    let class = binding_class(kind)?;
    access
        .access(class, space, binding)
        .map(BindingAccess::from_shader)
}

pub fn any_access(access: &AccessSet, space: u32, binding: u32) -> Option<BindingAccess> {
    access
        .any_access(space, binding)
        .map(BindingAccess::from_shader)
}

pub fn direct3d(bytecode: &[u8]) -> Option<AccessSet> {
    godray_direct3d::windows::shader_access(bytecode).filter(|access| access.complete)
}

pub fn annotate_constants(
    bindings: &mut [crate::constants::ConstantBinding],
    stages: &std::collections::BTreeMap<String, Option<AccessSet>>,
    class: BindingClass,
) {
    for item in bindings {
        if !matches!(
            item.kind,
            crate::constants::ConstantKind::ConstantBuffer
                | crate::constants::ConstantKind::RootConstants
        ) {
            continue;
        }
        let Some(binding) = item.binding else {
            continue;
        };
        let set = item.set.unwrap_or(0);
        let Some(Some(access)) = stages.get(&item.stage) else {
            continue;
        };
        if let Some(role) = access.access(class, set, binding) {
            item.access = Some(BindingAccess::from_shader(role));
        }
    }
}
