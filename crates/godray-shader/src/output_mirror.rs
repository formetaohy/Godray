use crate::interface::{MeshBuiltIn, ScalarType};
use crate::meshout::LeafKind;

pub const DOMAIN_OUTER_SLOTS: u32 = 4;
pub const DOMAIN_INNER_SLOTS: u32 = 2;
pub const DOMAIN_HEADER_BYTES: u32 = 256;
pub const DOMAIN_CURSOR_OFFSET: u32 = 0;
pub const DOMAIN_OVERFLOW_OFFSET: u32 = 4;
pub const DOMAIN_META_STRIDE: u32 = 40;
pub const DOMAIN_META_PATCH_OFFSET: u32 = 0;
pub const DOMAIN_META_COORD_OFFSET: u32 = 4;
pub const DOMAIN_META_OUTER_OFFSET: u32 = 16;
pub const DOMAIN_META_INNER_OFFSET: u32 = 32;
pub const GEOMETRY_HEADER_BYTES: u32 = 256;
pub const GEOMETRY_CURSOR_OFFSET: u32 = 0;
pub const GEOMETRY_OVERFLOW_OFFSET: u32 = 4;
pub const GEOMETRY_META_EMITTED: u32 = 1;
pub const GEOMETRY_META_CUT_AFTER: u32 = 2;

const SYSTEM_VALUE_POSITION: u32 = 3;
const SYSTEM_VALUE_RENDER_TARGET_ARRAY_INDEX: u32 = 4;
const SYSTEM_VALUE_VIEWPORT_ARRAY_INDEX: u32 = 5;
const SYSTEM_VALUE_CLIP_DISTANCE: u32 = 6;
const SYSTEM_VALUE_CULL_DISTANCE: u32 = 7;
const SYSTEM_VALUE_PRIMITIVE_ID: u32 = 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OutputMapping {
    pub span: u32,
    pub vertex_base: u32,
    pub instance_base: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct SignatureSlot {
    pub name: String,
    pub semantic_index: u32,
    pub sig_id: u32,
    pub row: u32,
    pub row_count: u8,
    pub start_column: u8,
    pub column_count: u8,
    pub scalar: ScalarType,
    pub system_value: u32,
    pub offset: u32,
    pub leaf: LeafKind,
}

impl SignatureSlot {
    pub fn built_in(&self) -> Option<MeshBuiltIn> {
        match self.system_value {
            SYSTEM_VALUE_POSITION => Some(MeshBuiltIn::Position),
            SYSTEM_VALUE_CLIP_DISTANCE => Some(MeshBuiltIn::ClipDistance),
            SYSTEM_VALUE_CULL_DISTANCE => Some(MeshBuiltIn::CullDistance),
            SYSTEM_VALUE_PRIMITIVE_ID => Some(MeshBuiltIn::PrimitiveId),
            SYSTEM_VALUE_RENDER_TARGET_ARRAY_INDEX => Some(MeshBuiltIn::Layer),
            SYSTEM_VALUE_VIEWPORT_ARRAY_INDEX => Some(MeshBuiltIn::ViewportIndex),
            other if other != 0 => Some(MeshBuiltIn::Other(other)),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct OutputMirror {
    pub stride: u32,
    pub slot: Vec<SignatureSlot>,
    pub uav_slot: u32,
    pub range_id: u32,
}

impl OutputMirror {
    pub fn vertex_offset(&self, slot_index: u64) -> u64 {
        slot_index * u64::from(self.stride)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GeometryStageInfo {
    pub input_primitive: u32,
    pub max_vertex_count: u32,
    pub output_stream_mask: u32,
    pub output_topology: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HullStageInfo {
    pub input_control_points: u32,
    pub output_control_points: u32,
    pub domain: u32,
    pub partitioning: u32,
    pub output_primitive: u32,
    pub max_tess_factor: f32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PatchFactor {
    pub sig_id: u32,
    pub row: u32,
    pub index: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DomainStageInfo {
    pub domain: u32,
    pub input_control_points: u32,
    pub outer: Vec<PatchFactor>,
    pub inner: Vec<PatchFactor>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GeometryAddressing {
    Primitive { input_primitives: u32 },
    Ticket { capacity: u32 },
}
