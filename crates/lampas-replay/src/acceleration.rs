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

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::GraphicsApi;
    use lampas_model::vulkan::{
        AccelerationStructure, AccelerationStructureBuild, BuildRanges,
        acceleration::{
            ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR, ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR,
            ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX,
        },
    };

    #[test]
    fn effective_acceleration_structure_kind_uses_generic_build_type() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let id = ObjectId::from_raw(1);
        capture.objects.insert(
            id,
            Some(0),
            String::new(),
            Object::AccelerationStructure(AccelerationStructure {
                kind: ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR,
                ..Default::default()
            }),
        );
        assert_eq!(
            crate::acceleration::effective_acceleration_structure_kind(&capture, id),
            Some(ACCELERATION_STRUCTURE_TYPE_GENERIC_KHR)
        );
        capture.acceleration_builds.insert(
            id,
            vec![AccelerationStructureBuild {
                destination: id,
                source: None,
                ty: ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX,
                flags: 0,
                mode: 0,
                geometries: Vec::new(),
                ranges: BuildRanges::Direct(Vec::new()),
                scratch: lampas_model::vulkan::BufferSlice {
                    buffer: ObjectId::NONE,
                    offset: 0,
                },
            }],
        );
        assert_eq!(
            crate::acceleration::effective_acceleration_structure_kind(&capture, id),
            Some(ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX)
        );
        let explicit = ObjectId::from_raw(2);
        capture.objects.insert(
            explicit,
            Some(0),
            String::new(),
            Object::AccelerationStructure(AccelerationStructure {
                kind: ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR,
                ..Default::default()
            }),
        );
        assert_eq!(
            crate::acceleration::effective_acceleration_structure_kind(&capture, explicit),
            Some(ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR)
        );
    }
}
