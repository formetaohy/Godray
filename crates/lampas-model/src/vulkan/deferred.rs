use lampas_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredOperationKind {
    BuildAccelerationStructures,
    CopyAccelerationStructure,
    CopyAccelerationStructureToMemory,
    CopyMemoryToAccelerationStructure,
    BuildMicromaps,
    CopyMicromap,
    CopyMicromapToMemory,
    CopyMemoryToMicromap,
    CreateRayTracingPipelines,
    CreateDataGraphPipelines,
}

impl DeferredOperationKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::BuildAccelerationStructures => "build-acceleration-structures",
            Self::CopyAccelerationStructure => "copy-acceleration-structure",
            Self::CopyAccelerationStructureToMemory => "copy-acceleration-structure-to-memory",
            Self::CopyMemoryToAccelerationStructure => "copy-memory-to-acceleration-structure",
            Self::BuildMicromaps => "build-micromaps",
            Self::CopyMicromap => "copy-micromap",
            Self::CopyMicromapToMemory => "copy-micromap-to-memory",
            Self::CopyMemoryToMicromap => "copy-memory-to-micromap",
            Self::CreateRayTracingPipelines => "create-ray-tracing-pipelines",
            Self::CreateDataGraphPipelines => "create-data-graph-pipelines",
        }
    }

    pub fn encode(self, writer: &mut Writer) {
        writer.u8(match self {
            Self::BuildAccelerationStructures => 0,
            Self::CopyAccelerationStructure => 1,
            Self::CopyAccelerationStructureToMemory => 2,
            Self::CopyMemoryToAccelerationStructure => 3,
            Self::BuildMicromaps => 4,
            Self::CopyMicromap => 5,
            Self::CopyMicromapToMemory => 6,
            Self::CopyMemoryToMicromap => 7,
            Self::CreateRayTracingPipelines => 8,
            Self::CreateDataGraphPipelines => 9,
        });
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::BuildAccelerationStructures,
            1 => Self::CopyAccelerationStructure,
            2 => Self::CopyAccelerationStructureToMemory,
            3 => Self::CopyMemoryToAccelerationStructure,
            4 => Self::BuildMicromaps,
            5 => Self::CopyMicromap,
            6 => Self::CopyMicromapToMemory,
            7 => Self::CopyMemoryToMicromap,
            8 => Self::CreateRayTracingPipelines,
            9 => Self::CreateDataGraphPipelines,
            value => {
                return Err(Error::UnknownTag {
                    kind: "deferred operation",
                    value: u32::from(value),
                });
            }
        })
    }
}
