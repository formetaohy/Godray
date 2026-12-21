use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::vulkan::{AccelerationStructureBuild, Object};

use lampas_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR;

pub fn effective_acceleration_structure_kind(capture: &Capture, id: ObjectId) -> Option<u32> {
    let entry = capture.objects.get(id)?;
    let Object::AccelerationStructure(structure) = &entry.object else {
        return None;
    };
    if structure.kind != ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR {
        return Some(structure.kind);
    }
    capture
        .acceleration_builds
        .get(&id)
        .and_then(|chain| chain.last())
        .map(|build| build.ty)
        .or(Some(structure.kind))
}

pub fn build_acceleration_structure_kind(build: &AccelerationStructureBuild) -> u32 {
    build.ty
}
