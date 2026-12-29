use std::fmt;

pub const MAX_CHUNK_BYTES: u64 = 1 << 30;
pub const END_PAYLOAD_LEN: u32 = 24;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ChunkId(u32);

pub const fn chunk_id(name: &[u8; 4]) -> ChunkId {
    ChunkId(u32::from_le_bytes([name[0], name[1], name[2], name[3]]))
}

impl ChunkId {
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }

    pub const fn bytes(self) -> [u8; 4] {
        self.0.to_le_bytes()
    }
}

impl fmt::Display for ChunkId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.bytes();
        for byte in bytes {
            if byte.is_ascii_graphic() {
                formatter.write_str(&(byte as char).to_string())?;
            } else {
                write!(formatter, "\\x{byte:02x}")?;
            }
        }
        Ok(())
    }
}

pub mod ids {
    use super::{ChunkId, chunk_id};

    pub const CAPTURE_INFO: ChunkId = chunk_id(b"CINF");
    pub const CAPTURE_ENVIRONMENT: ChunkId = chunk_id(b"CENV");
    pub const INSTANCE: ChunkId = chunk_id(b"INST");
    pub const PHYSICAL_DEVICE: ChunkId = chunk_id(b"PHYS");
    pub const DRIVER_STATE: ChunkId = chunk_id(b"DRVS");
    pub const DEVICE: ChunkId = chunk_id(b"DEVI");
    pub const OBJECT_CREATED: ChunkId = chunk_id(b"OBJC");
    pub const OBJECT_DESTROYED: ChunkId = chunk_id(b"OBJD");
    pub const OBJECT_NAMED: ChunkId = chunk_id(b"OBJN");
    pub const ANNOTATION: ChunkId = chunk_id(b"ANNO");
    pub const OBJECT_MEMORY: ChunkId = chunk_id(b"OBJM");
    pub const BUFFER_ADDRESS: ChunkId = chunk_id(b"BADR");
    pub const IMAGE_VIEW_HANDLE: ChunkId = chunk_id(b"IVHK");
    pub const IMAGE_VIEW_ADDRESS: ChunkId = chunk_id(b"IVAD");
    pub const COMBINED_IMAGE_SAMPLER_INDEX: ChunkId = chunk_id(b"IVCI");
    pub const INTERNAL_HANDLE: ChunkId = chunk_id(b"IHNV");
    pub const DEVICE_FAULT: ChunkId = chunk_id(b"DFLT");
    pub const SHADER_INSTRUMENTATION_VALUES: ChunkId = chunk_id(b"SIVL");
    pub const PRESENT_TIMING: ChunkId = chunk_id(b"PRTI");
    pub const DESCRIPTOR_WRITE: ChunkId = chunk_id(b"DSET");
    pub const DESCRIPTOR_BUFFER_SET: ChunkId = chunk_id(b"DSBF");
    pub const IMAGE_STATE: ChunkId = chunk_id(b"IMGS");
    pub const IMAGE_MEMORY: ChunkId = chunk_id(b"IMMM");
    pub const CONTENT: ChunkId = chunk_id(b"CONT");
    pub const CONTENT_HEADER: ChunkId = chunk_id(b"CNTH");
    pub const CONTENT_SUMMARY: ChunkId = chunk_id(b"CNTS");
    pub const CONTENT_STATS: ChunkId = chunk_id(b"CNST");
    pub const CONTENT_REUSE: ChunkId = chunk_id(b"CREU");
    pub const CONTENT_PART_REUSE: ChunkId = chunk_id(b"CPRU");
    pub const QUEUE: ChunkId = chunk_id(b"QUEU");
    pub const WARNING: ChunkId = chunk_id(b"WARN");
    pub const COMMAND_BUFFER: ChunkId = chunk_id(b"CMDB");
    pub const COMMAND: ChunkId = chunk_id(b"COMD");
    pub const SUBMIT: ChunkId = chunk_id(b"SUBM");
    pub const ACQUIRE: ChunkId = chunk_id(b"ACQU");
    pub const PRESENT: ChunkId = chunk_id(b"PRES");
    pub const FRAME_BEGIN: ChunkId = chunk_id(b"FRMB");
    pub const FRAME_END: ChunkId = chunk_id(b"FRME");
    pub const FRAME_SEMAPHORES: ChunkId = chunk_id(b"FRMS");
    pub const FRAME_TIMELINE: ChunkId = chunk_id(b"FRMT");
    pub const SEMAPHORE_EXTERNAL: ChunkId = chunk_id(b"SEXT");
    pub const QUERY_RESULT: ChunkId = chunk_id(b"QRES");
    pub const QUERY_CLOCK: ChunkId = chunk_id(b"QCLK");
    pub const CAPTURE_OVERHEAD: ChunkId = chunk_id(b"OVER");
    pub const HOST_EVENT: ChunkId = chunk_id(b"HEVT");
    pub const QUERY_POOL_RESET: ChunkId = chunk_id(b"QRST");
    pub const SHADER_GROUP_HANDLES: ChunkId = chunk_id(b"SGHH");
    pub const ACCELERATION_STRUCTURE_BUILDS: ChunkId = chunk_id(b"ABLD");
    pub const MICROMAP_BUILDS: ChunkId = chunk_id(b"MBLD");
    pub const REPLAY_BLOCKER: ChunkId = chunk_id(b"BLKR");
    pub const COMMAND_INDEX: ChunkId = chunk_id(b"RIDX");
    pub const SPARSE_BIND: ChunkId = chunk_id(b"SPRS");
    pub const SPARSE_IMAGE_MEMORY: ChunkId = chunk_id(b"SPIM");
    pub const SPARSE_BUFFER_MEMORY: ChunkId = chunk_id(b"SPBM");
    pub const HOST_IMAGE: ChunkId = chunk_id(b"HIMG");
    pub const HOST_DESCRIPTOR: ChunkId = chunk_id(b"HDSC");
    pub const HOST_WRITE: ChunkId = chunk_id(b"HWRM");
    pub const HOST_BORDER_COLOR: ChunkId = chunk_id(b"HBCL");
    pub const INDIRECT2_LAYOUT: ChunkId = chunk_id(b"TRI2");
    pub const INDIRECT_ACCELERATION_LAYOUT: ChunkId = chunk_id(b"IACC");
    pub const EVENT_STATES: ChunkId = chunk_id(b"EVST");
    pub const DEDUP_BLOCK: ChunkId = chunk_id(b"DEDB");
    pub const DEDUP_INDEX: ChunkId = chunk_id(b"DEDI");
    pub const SECTION_DIRECTORY: ChunkId = chunk_id(b"SDIR");
    pub const END: ChunkId = chunk_id(b"END ");
    pub const D3D_CAPTURE_INFO: ChunkId = chunk_id(b"D3CI");
    pub const D3D_DEVICE: ChunkId = chunk_id(b"D3DV");
    pub const D3D_RESOURCE: ChunkId = chunk_id(b"D3DR");
    pub const D3D_ROOT_SIGNATURE: ChunkId = chunk_id(b"D3RS");
    pub const D3D_PIPELINE: ChunkId = chunk_id(b"D3PS");
    pub const D3D_DESCRIPTOR_HEAP: ChunkId = chunk_id(b"D3DH");
    pub const D3D_DESCRIPTOR: ChunkId = chunk_id(b"D3DD");
    pub const D3D_SUBMISSION: ChunkId = chunk_id(b"D3DS");
    pub const D3D_FRAME_BEGIN: ChunkId = chunk_id(b"D3FB");
    pub const D3D_FRAME_END: ChunkId = chunk_id(b"D3FE");
    pub const D3D_CONTENT: ChunkId = chunk_id(b"D3DC");
    pub const D3D_CONTENT_BLOCKS: ChunkId = chunk_id(b"D3CB");
    pub const D3D_CONTENT_PART: ChunkId = chunk_id(b"D3CP");
    pub const D3D_CONTENT_PART_BLOCKS: ChunkId = chunk_id(b"D3CQ");
    pub const D3D_CONTENT_SPARSE: ChunkId = chunk_id(b"D3CX");
    pub const D3D_BLOCKER: ChunkId = chunk_id(b"D3DB");
    pub const D3D_WARNING: ChunkId = chunk_id(b"D3DW");
    pub const D3D_QUEUE: ChunkId = chunk_id(b"D3Q ");
    pub const D3D_FENCE: ChunkId = chunk_id(b"D3FN");
    pub const D3D_HEAP: ChunkId = chunk_id(b"D3HP");
    pub const D3D_QUERY_HEAP: ChunkId = chunk_id(b"D3QH");
    pub const D3D_COMMAND_SIGNATURE: ChunkId = chunk_id(b"D3CS");
    pub const D3D_SWAPCHAIN: ChunkId = chunk_id(b"D3SC");
    pub const D3D_PRESENT: ChunkId = chunk_id(b"D3PR");
    pub const D3D_QUERY_RESULT: ChunkId = chunk_id(b"D3QR");
    pub const D3D_FENCE_VALUE: ChunkId = chunk_id(b"D3FV");
    pub const D3D_TILE_MAPPING: ChunkId = chunk_id(b"D3TM");
    pub const D3D_RESOURCE_STATE: ChunkId = chunk_id(b"D3ST");
    pub const D3D_RESOURCE_LAYOUT: ChunkId = chunk_id(b"D3LY");
    pub const D3D_STATE_OBJECT: ChunkId = chunk_id(b"D3SO");
    pub const D3D_STATE_IDENTIFIER: ChunkId = chunk_id(b"D3SI");
    pub const D3D_BUFFER_ADDRESS: ChunkId = chunk_id(b"D3BA");
    pub const D3D_META_COMMAND: ChunkId = chunk_id(b"D3MC");
    pub const D3D_PROTECTED_SESSION: ChunkId = chunk_id(b"D3PT");
    pub const D3D_PROTECTED_OBJECT: ChunkId = chunk_id(b"D3PO");
    pub const D3D_SHADER_CACHE_SESSION: ChunkId = chunk_id(b"D3SS");
    pub const D3D_PSDB_BINDING: ChunkId = chunk_id(b"D3PB");
    pub const D3D_APPLICATION_IDENTITY: ChunkId = chunk_id(b"D3AI");
    pub const D3D_STATE_OBJECT_DATABASE: ChunkId = chunk_id(b"D3SB");
    pub const D3D_STATE_OBJECT_DATABASE_OPERATION: ChunkId = chunk_id(b"D3DO");
    pub const D3D_STATE_OBJECT_DATABASE_CAPTURE: ChunkId = chunk_id(b"D3DX");
    pub const D3D_ANNOTATION_MODE: ChunkId = chunk_id(b"D3AM");
    pub const D3D_DRIVER_MESSAGE: ChunkId = chunk_id(b"D3DM");
    pub const D3D_DUMP_FILE: ChunkId = chunk_id(b"D3DF");
    pub const D3D_VIDEO: ChunkId = chunk_id(b"D3VD");
    pub const D3D_VIDEO_PRESTATE: ChunkId = chunk_id(b"D3VP");
    pub const D3D_ACCELERATION_PRESTATE: ChunkId = chunk_id(b"D3AX");
    pub const D3D_FAULT: ChunkId = chunk_id(b"D3FT");
    pub const D3D_RUNTIME: ChunkId = chunk_id(b"D3RT");
    pub const D3D_DEPTH_UAV: ChunkId = chunk_id(b"D3DU");
    pub const D3D_DEBUG_BREAK: ChunkId = chunk_id(b"D3BR");
    pub const D3D_BYTE_OFFSET_VIEW: ChunkId = chunk_id(b"D3BO");
    pub const D3D_GROUP_SHARED: ChunkId = chunk_id(b"D3GS");
    pub const D3D_RAYTRACING2: ChunkId = chunk_id(b"D3R2");
    pub const D3D11_CAPTURE_INFO: ChunkId = chunk_id(b"D1CI");
    pub const D3D11_DEVICE: ChunkId = chunk_id(b"D1DV");
    pub const D3D11_RESOURCE: ChunkId = chunk_id(b"D1DR");
    pub const D3D11_SHADER: ChunkId = chunk_id(b"D1SH");
    pub const D3D11_INPUT_LAYOUT: ChunkId = chunk_id(b"D1IL");
    pub const D3D11_VIEW: ChunkId = chunk_id(b"D1VW");
    pub const D3D11_STATE: ChunkId = chunk_id(b"D1ST");
    pub const D3D11_SWAPCHAIN: ChunkId = chunk_id(b"D1SC");
    pub const D3D11_COMMANDS: ChunkId = chunk_id(b"D1CM");
    pub const D3D11_FRAME_BEGIN: ChunkId = chunk_id(b"D1FB");
    pub const D3D11_FRAME_END: ChunkId = chunk_id(b"D1FE");
    pub const D3D11_CONTENT: ChunkId = chunk_id(b"D1DC");
    pub const D3D11_CONTENT_BLOCKS: ChunkId = chunk_id(b"D1CB");
    pub const D3D11_CONTENT_PART: ChunkId = chunk_id(b"D1CP");
    pub const D3D11_CONTENT_PART_BLOCKS: ChunkId = chunk_id(b"D1CQ");
    pub const D3D11_PRESENT: ChunkId = chunk_id(b"D1PR");
    pub const D3D11_BLOCKER: ChunkId = chunk_id(b"D1DB");
    pub const D3D11_WARNING: ChunkId = chunk_id(b"D1DW");
    pub const D3D11_QUERY: ChunkId = chunk_id(b"D1QR");
    pub const D3D11_QUERY_RESULT: ChunkId = chunk_id(b"D1QV");
    pub const D3D11_COMMAND_LIST: ChunkId = chunk_id(b"D1CL");
    pub const D3D11_COUNTER: ChunkId = chunk_id(b"D1CT");
    pub const D3D11_CONTEXT_STATE: ChunkId = chunk_id(b"D1CS");
    pub const D3D11_FENCE: ChunkId = chunk_id(b"D1FN");
    pub const D3D11_TILE_OPERATION: ChunkId = chunk_id(b"D1TO");
    pub const D3D11_CLASS_LINKAGE: ChunkId = chunk_id(b"D1LK");
    pub const D3D11_CLASS_INSTANCE: ChunkId = chunk_id(b"D1IN");
    pub const D3D11_SWAPCHAIN_RESIZE: ChunkId = chunk_id(b"D1SR");
    pub const D3D11_VIDEO: ChunkId = chunk_id(b"D1VD");
    pub const D3D11_FAULT: ChunkId = chunk_id(b"D1FT");
    pub const DIAGNOSTIC: ChunkId = chunk_id(b"DIAG");
    pub const METAL_CAPTURE_INFO: ChunkId = chunk_id(b"MTCI");
    pub const METAL_DEVICE: ChunkId = chunk_id(b"MTDV");
    pub const METAL_RESOURCE: ChunkId = chunk_id(b"MTRS");
    pub const METAL_LIBRARY: ChunkId = chunk_id(b"MTLB");
    pub const METAL_DYNAMIC_LIBRARY: ChunkId = chunk_id(b"MTDY");
    pub const METAL_FUNCTION: ChunkId = chunk_id(b"MTFN");
    pub const METAL_FUNCTION_DESCRIPTOR: ChunkId = chunk_id(b"MTFD");
    pub const METAL_BINARY_FUNCTION: ChunkId = chunk_id(b"MTBF");
    pub const METAL_PIPELINE_LINKING: ChunkId = chunk_id(b"MTPL");
    pub const METAL_PIPELINE_SPECIALIZATION: ChunkId = chunk_id(b"MTSZ");
    pub const METAL_RENDER_PIPELINE: ChunkId = chunk_id(b"MTRP");
    pub const METAL_COMPUTE_PIPELINE: ChunkId = chunk_id(b"MTCP");
    pub const METAL_DEPTH_STENCIL: ChunkId = chunk_id(b"MTDS");
    pub const METAL_SAMPLER: ChunkId = chunk_id(b"MTSP");
    pub const METAL_ARGUMENT_TABLE: ChunkId = chunk_id(b"MTAT");
    pub const METAL_FUNCTION_HANDLE: ChunkId = chunk_id(b"MTHD");
    pub const METAL_FUNCTION_TABLE_STATE: ChunkId = chunk_id(b"MTFT");
    pub const METAL_MACHINE_LEARNING_PIPELINE: ChunkId = chunk_id(b"MTML");
    pub const METAL_HEAP_PLACEMENT: ChunkId = chunk_id(b"MTHP");
    pub const METAL_TEXTURE_VIEW_POOL: ChunkId = chunk_id(b"MTPV");
    pub const METAL_TEXTURE_VIEW: ChunkId = chunk_id(b"MTTV");
    pub const METAL_RESIDENCY_SET: ChunkId = chunk_id(b"MTRZ");
    pub const METAL_RESIDENCY_SET_STATE: ChunkId = chunk_id(b"MTRT");
    pub const METAL_RESIDENCY_SET_QUEUE_BINDING: ChunkId = chunk_id(b"MTRQ");
    pub const METAL_FRAME_BEGIN: ChunkId = chunk_id(b"MTFB");
    pub const METAL_FRAME_END: ChunkId = chunk_id(b"MTFE");
    pub const METAL_COMMANDS: ChunkId = chunk_id(b"MTCM");
    pub const METAL_INDIRECT_COMMANDS: ChunkId = chunk_id(b"MTIC");
    pub const METAL_PRESENT: ChunkId = chunk_id(b"MTPR");
    pub const METAL_CONTENT: ChunkId = chunk_id(b"MTCT");
    pub const METAL_CONTENT_BLOCKS: ChunkId = chunk_id(b"MTCB");
    pub const METAL_CONTENT_PART: ChunkId = chunk_id(b"MTPT");
    pub const METAL_CONTENT_PART_BLOCKS: ChunkId = chunk_id(b"MTPQ");
    pub const METAL_BLOCKER: ChunkId = chunk_id(b"MTBL");
    pub const METAL_WARNING: ChunkId = chunk_id(b"MTWN");
    pub const METAL_GPU_TIMING: ChunkId = chunk_id(b"MTGT");
    pub const CALL_STACK: ChunkId = chunk_id(b"LSTK");
    pub const RESOURCE_STACK: ChunkId = chunk_id(b"RSTK");
    pub const EVENT_STACKS: ChunkId = chunk_id(b"ESTK");
    pub const COMMAND_STACK: ChunkId = chunk_id(b"CSTK");
    pub const SHADER_DEBUG_FILE: ChunkId = chunk_id(b"SHDB");

    pub const KNOWN: [ChunkId; 190] = [
        CAPTURE_INFO,
        CAPTURE_ENVIRONMENT,
        INSTANCE,
        PHYSICAL_DEVICE,
        DRIVER_STATE,
        DEVICE,
        OBJECT_CREATED,
        OBJECT_DESTROYED,
        OBJECT_NAMED,
        ANNOTATION,
        OBJECT_MEMORY,
        BUFFER_ADDRESS,
        IMAGE_VIEW_HANDLE,
        IMAGE_VIEW_ADDRESS,
        COMBINED_IMAGE_SAMPLER_INDEX,
        INTERNAL_HANDLE,
        DEVICE_FAULT,
        SHADER_INSTRUMENTATION_VALUES,
        PRESENT_TIMING,
        DESCRIPTOR_WRITE,
        DESCRIPTOR_BUFFER_SET,
        IMAGE_STATE,
        IMAGE_MEMORY,
        CONTENT,
        CONTENT_HEADER,
        CONTENT_SUMMARY,
        CONTENT_STATS,
        CONTENT_REUSE,
        CONTENT_PART_REUSE,
        QUEUE,
        WARNING,
        COMMAND_BUFFER,
        COMMAND,
        SUBMIT,
        ACQUIRE,
        PRESENT,
        FRAME_BEGIN,
        FRAME_END,
        FRAME_SEMAPHORES,
        FRAME_TIMELINE,
        SEMAPHORE_EXTERNAL,
        QUERY_RESULT,
        QUERY_CLOCK,
        CAPTURE_OVERHEAD,
        HOST_EVENT,
        QUERY_POOL_RESET,
        SHADER_GROUP_HANDLES,
        ACCELERATION_STRUCTURE_BUILDS,
        MICROMAP_BUILDS,
        REPLAY_BLOCKER,
        COMMAND_INDEX,
        SPARSE_BIND,
        SPARSE_IMAGE_MEMORY,
        SPARSE_BUFFER_MEMORY,
        HOST_IMAGE,
        HOST_DESCRIPTOR,
        HOST_WRITE,
        HOST_BORDER_COLOR,
        INDIRECT2_LAYOUT,
        EVENT_STATES,
        DEDUP_BLOCK,
        DEDUP_INDEX,
        SECTION_DIRECTORY,
        END,
        D3D_CAPTURE_INFO,
        D3D_DEVICE,
        D3D_RESOURCE,
        D3D_ROOT_SIGNATURE,
        D3D_PIPELINE,
        D3D_DESCRIPTOR_HEAP,
        D3D_DESCRIPTOR,
        D3D_SUBMISSION,
        D3D_FRAME_BEGIN,
        D3D_FRAME_END,
        D3D_CONTENT,
        D3D_CONTENT_BLOCKS,
        D3D_CONTENT_PART,
        D3D_CONTENT_PART_BLOCKS,
        D3D_CONTENT_SPARSE,
        D3D_BLOCKER,
        D3D_WARNING,
        D3D_QUEUE,
        D3D_FENCE,
        D3D_HEAP,
        D3D_QUERY_HEAP,
        D3D_COMMAND_SIGNATURE,
        D3D_SWAPCHAIN,
        D3D_PRESENT,
        D3D_QUERY_RESULT,
        D3D_FENCE_VALUE,
        D3D_TILE_MAPPING,
        D3D_RESOURCE_STATE,
        D3D_RESOURCE_LAYOUT,
        D3D_STATE_OBJECT,
        D3D_STATE_IDENTIFIER,
        D3D_BUFFER_ADDRESS,
        D3D_META_COMMAND,
        D3D_PROTECTED_SESSION,
        D3D_PROTECTED_OBJECT,
        D3D_SHADER_CACHE_SESSION,
        D3D_PSDB_BINDING,
        D3D_APPLICATION_IDENTITY,
        D3D_STATE_OBJECT_DATABASE,
        D3D_STATE_OBJECT_DATABASE_OPERATION,
        D3D_STATE_OBJECT_DATABASE_CAPTURE,
        D3D_ANNOTATION_MODE,
        D3D_DRIVER_MESSAGE,
        D3D_DUMP_FILE,
        D3D_VIDEO,
        D3D_VIDEO_PRESTATE,
        D3D_ACCELERATION_PRESTATE,
        D3D_FAULT,
        D3D_RUNTIME,
        D3D_DEPTH_UAV,
        D3D_DEBUG_BREAK,
        D3D_BYTE_OFFSET_VIEW,
        D3D_GROUP_SHARED,
        D3D_RAYTRACING2,
        D3D11_CAPTURE_INFO,
        D3D11_DEVICE,
        D3D11_RESOURCE,
        D3D11_SHADER,
        D3D11_INPUT_LAYOUT,
        D3D11_VIEW,
        D3D11_STATE,
        D3D11_SWAPCHAIN,
        D3D11_COMMANDS,
        D3D11_FRAME_BEGIN,
        D3D11_FRAME_END,
        D3D11_CONTENT,
        D3D11_CONTENT_BLOCKS,
        D3D11_CONTENT_PART,
        D3D11_CONTENT_PART_BLOCKS,
        D3D11_PRESENT,
        D3D11_BLOCKER,
        D3D11_WARNING,
        D3D11_QUERY,
        D3D11_QUERY_RESULT,
        D3D11_COMMAND_LIST,
        D3D11_COUNTER,
        D3D11_CONTEXT_STATE,
        D3D11_FENCE,
        D3D11_TILE_OPERATION,
        D3D11_CLASS_LINKAGE,
        D3D11_CLASS_INSTANCE,
        D3D11_SWAPCHAIN_RESIZE,
        D3D11_VIDEO,
        D3D11_FAULT,
        METAL_CAPTURE_INFO,
        METAL_DEVICE,
        METAL_RESOURCE,
        METAL_LIBRARY,
        METAL_DYNAMIC_LIBRARY,
        METAL_FUNCTION,
        METAL_FUNCTION_DESCRIPTOR,
        METAL_BINARY_FUNCTION,
        METAL_PIPELINE_LINKING,
        METAL_PIPELINE_SPECIALIZATION,
        METAL_RENDER_PIPELINE,
        METAL_COMPUTE_PIPELINE,
        METAL_DEPTH_STENCIL,
        METAL_SAMPLER,
        METAL_ARGUMENT_TABLE,
        METAL_FUNCTION_HANDLE,
        METAL_FUNCTION_TABLE_STATE,
        METAL_MACHINE_LEARNING_PIPELINE,
        METAL_HEAP_PLACEMENT,
        METAL_TEXTURE_VIEW_POOL,
        METAL_TEXTURE_VIEW,
        METAL_RESIDENCY_SET,
        METAL_RESIDENCY_SET_STATE,
        METAL_RESIDENCY_SET_QUEUE_BINDING,
        METAL_FRAME_BEGIN,
        METAL_FRAME_END,
        METAL_COMMANDS,
        METAL_INDIRECT_COMMANDS,
        METAL_PRESENT,
        METAL_CONTENT,
        METAL_CONTENT_BLOCKS,
        METAL_CONTENT_PART,
        METAL_CONTENT_PART_BLOCKS,
        METAL_BLOCKER,
        METAL_WARNING,
        METAL_GPU_TIMING,
        CALL_STACK,
        RESOURCE_STACK,
        EVENT_STACKS,
        COMMAND_STACK,
        SHADER_DEBUG_FILE,
        DIAGNOSTIC,
    ];
}
