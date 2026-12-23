use crate::error::{Error, Result};

const VERSION_1_0: u32 = 0x10;
const NULL_REF: u32 = 0xffff_ffff;
const MAX_PARTS: u32 = 64;
const MAX_RECORDS: u32 = 1 << 20;

const PART_STRING_BUFFER: u32 = 1;
const PART_INDEX_ARRAYS: u32 = 2;
const PART_RESOURCE_TABLE: u32 = 3;
const PART_FUNCTION_TABLE: u32 = 4;
const PART_RAW_BYTES: u32 = 5;
const PART_SUBOBJECT_TABLE: u32 = 6;
const PART_NODE_ID_TABLE: u32 = 7;
const PART_NODE_IO_ATTRIB_TABLE: u32 = 8;
const PART_NODE_FUNC_ATTRIB_TABLE: u32 = 9;
const PART_IO_NODE_TABLE: u32 = 10;
const PART_NODE_SHADER_INFO_TABLE: u32 = 11;
const PART_SIGNATURE_ELEMENT_TABLE: u32 = 13;
const PART_VS_INFO_TABLE: u32 = 14;
const PART_PS_INFO_TABLE: u32 = 15;
const PART_HS_INFO_TABLE: u32 = 16;
const PART_DS_INFO_TABLE: u32 = 17;
const PART_GS_INFO_TABLE: u32 = 18;
const PART_CS_INFO_TABLE: u32 = 19;
const PART_MS_INFO_TABLE: u32 = 20;
const PART_AS_INFO_TABLE: u32 = 21;
const PART_EXTENDED_PROPERTIES_TABLE: u32 = 22;
const PART_MATRIX_SHAPE_TABLE: u32 = 23;
const PART_MATRIX_CONSTRUCTION_TABLE: u32 = 24;
const PART_MATRIX_VECTOR_MULTIPLY_TABLE: u32 = 25;
const PART_WAVE_MATRIX_MULTIPLY_TABLE: u32 = 26;
const PART_GROUP_MATRIX_MULTIPLY_TABLE: u32 = 27;
const PART_OUTER_PRODUCT_TABLE: u32 = 28;
const PART_ACCUMULATE_STORE_TABLE: u32 = 29;

pub const RESOURCE_SRV: u32 = 0;
pub const RESOURCE_UAV: u32 = 1;
pub const RESOURCE_CBUFFER: u32 = 2;
pub const RESOURCE_SAMPLER: u32 = 3;

pub const KIND_INVALID: u32 = 0;
pub const KIND_TEXTURE_1D: u32 = 1;
pub const KIND_TEXTURE_2D: u32 = 2;
pub const KIND_TEXTURE_2D_MS: u32 = 3;
pub const KIND_TEXTURE_3D: u32 = 4;
pub const KIND_TEXTURE_CUBE: u32 = 5;
pub const KIND_TEXTURE_1D_ARRAY: u32 = 6;
pub const KIND_TEXTURE_2D_ARRAY: u32 = 7;
pub const KIND_TEXTURE_2D_MS_ARRAY: u32 = 8;
pub const KIND_TEXTURE_CUBE_ARRAY: u32 = 9;
pub const KIND_TYPED_BUFFER: u32 = 10;
pub const KIND_RAW_BUFFER: u32 = 11;
pub const KIND_STRUCTURED_BUFFER: u32 = 12;
pub const KIND_CBUFFER: u32 = 13;
pub const KIND_SAMPLER: u32 = 14;
pub const KIND_TBUFFER: u32 = 15;
pub const KIND_ACCELERATION_STRUCTURE: u32 = 16;
pub const KIND_FEEDBACK_TEXTURE_2D: u32 = 17;
pub const KIND_FEEDBACK_TEXTURE_2D_ARRAY: u32 = 18;

pub const RESOURCE_FLAG_GLOBALLY_COHERENT: u32 = 1;
pub const RESOURCE_FLAG_UAV_COUNTER: u32 = 1 << 1;
pub const RESOURCE_FLAG_RASTERIZER_ORDERED: u32 = 1 << 2;
pub const RESOURCE_FLAG_DYNAMIC_INDEXING: u32 = 1 << 3;

pub const SHADER_INVALID: u32 = 16;
pub const SHADER_VERTEX: u32 = 1;
pub const SHADER_PIXEL: u32 = 0;
pub const SHADER_GEOMETRY: u32 = 2;
pub const SHADER_HULL: u32 = 3;
pub const SHADER_DOMAIN: u32 = 4;
pub const SHADER_COMPUTE: u32 = 5;
pub const SHADER_MESH: u32 = 13;
pub const SHADER_AMPLIFICATION: u32 = 14;
pub const SHADER_NODE: u32 = 15;

pub const LAUNCH_BROADCASTING: u32 = 1;
pub const LAUNCH_COALESCING: u32 = 2;
pub const LAUNCH_THREAD: u32 = 3;

pub const SHADER_FLAG_NODE_PROGRAM_ENTRY: u32 = 1;

pub const FUNC_ATTRIB_ID: u32 = 1;
pub const FUNC_ATTRIB_NUM_THREADS: u32 = 2;
pub const FUNC_ATTRIB_SHARE_INPUT_OF: u32 = 3;
pub const FUNC_ATTRIB_DISPATCH_GRID: u32 = 4;
pub const FUNC_ATTRIB_MAX_RECURSION_DEPTH: u32 = 5;
pub const FUNC_ATTRIB_LOCAL_ROOT_ARGUMENTS_TABLE_INDEX: u32 = 6;
pub const FUNC_ATTRIB_MAX_DISPATCH_GRID: u32 = 7;

pub const IO_ATTRIB_OUTPUT_ID: u32 = 1;
pub const IO_ATTRIB_MAX_RECORDS: u32 = 2;
pub const IO_ATTRIB_MAX_RECORDS_SHARED_WITH: u32 = 3;
pub const IO_ATTRIB_RECORD_SIZE_IN_BYTES: u32 = 4;
pub const IO_ATTRIB_RECORD_DISPATCH_GRID: u32 = 5;
pub const IO_ATTRIB_OUTPUT_ARRAY_SIZE: u32 = 6;
pub const IO_ATTRIB_ALLOW_SPARSE_NODES: u32 = 7;
pub const IO_ATTRIB_RECORD_ALIGNMENT_IN_BYTES: u32 = 8;

pub const PROPERTY_FLAGS: u32 = 0;
pub const PROPERTY_MATRIX_CONSTRUCTION: u32 = 1;
pub const PROPERTY_THREAD_MATRIX_VECTOR_MULTIPLY: u32 = 2;
pub const PROPERTY_WAVE_MATRIX_MULTIPLY: u32 = 3;
pub const PROPERTY_GROUP_MATRIX_MULTIPLY: u32 = 4;
pub const PROPERTY_OUTER_PRODUCT: u32 = 5;
pub const PROPERTY_ACCUMULATE_STORE: u32 = 6;

pub const SCOPE_INPUT: u32 = 0x1;
pub const SCOPE_OUTPUT: u32 = 0x2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resource {
    pub class: u32,
    pub kind: u32,
    pub id: u32,
    pub space: u32,
    pub lower_bound: u32,
    pub upper_bound: u32,
    pub name: String,
    pub flags: u32,
}

impl Resource {
    pub fn count(&self) -> u32 {
        self.upper_bound
            .saturating_sub(self.lower_bound)
            .saturating_add(1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeId {
    pub name: String,
    pub index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FuncAttrib {
    Id(NodeId),
    NumThreads(Vec<u32>),
    ShareInputOf(NodeId),
    DispatchGrid(Vec<u32>),
    MaxRecursionDepth(u32),
    LocalRootArgumentsTableIndex(u32),
    MaxDispatchGrid(Vec<u32>),
    Unknown { kind: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordDispatchGrid {
    pub byte_offset: u16,
    pub num_components: u8,
    pub component_type: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IoAttrib {
    OutputId(NodeId),
    MaxRecords(u32),
    MaxRecordsSharedWith(u32),
    RecordSizeInBytes(u32),
    RecordDispatchGrid(RecordDispatchGrid),
    OutputArraySize(u32),
    AllowSparseNodes(u32),
    RecordAlignmentInBytes(u32),
    Unknown { kind: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IoNode {
    pub kind: u32,
    pub coherent: bool,
    pub track_rw_input_sharing: bool,
    pub attributes: Vec<IoAttrib>,
}

impl IoNode {
    pub fn input(&self) -> bool {
        self.kind & SCOPE_INPUT != 0
    }

    pub fn output(&self) -> bool {
        self.kind & SCOPE_OUTPUT != 0
    }

    pub fn attribute<T>(&self, pick: impl Fn(&IoAttrib) -> Option<T>) -> Option<T> {
        self.attributes.iter().find_map(pick)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeShaderInfo {
    pub launch_type: u32,
    pub group_shared_bytes: u32,
    pub attributes: Vec<FuncAttrib>,
    pub outputs: Vec<IoNode>,
    pub inputs: Vec<IoNode>,
}

impl NodeShaderInfo {
    pub fn num_threads(&self) -> [u32; 3] {
        for attribute in &self.attributes {
            if let FuncAttrib::NumThreads(values) = attribute {
                return [
                    values.first().copied().unwrap_or(1),
                    values.get(1).copied().unwrap_or(1),
                    values.get(2).copied().unwrap_or(1),
                ];
            }
        }
        [1, 1, 1]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureElement {
    pub semantic_name: String,
    pub semantic_indices: Vec<u32>,
    pub semantic_kind: u8,
    pub component_type: u8,
    pub interpolation_mode: u8,
    pub start_row: u8,
    pub columns: u8,
    pub start_column: u8,
    pub output_stream: u8,
    pub usage_mask: u8,
    pub dynamic_index_mask: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VertexStageInfo {
    pub input: Vec<SignatureElement>,
    pub output: Vec<SignatureElement>,
    pub view_id_output_mask: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PixelStageInfo {
    pub input: Vec<SignatureElement>,
    pub output: Vec<SignatureElement>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HullStageInfo {
    pub input: Vec<SignatureElement>,
    pub output: Vec<SignatureElement>,
    pub patch_constant_output: Vec<SignatureElement>,
    pub input_control_point_count: u8,
    pub output_control_point_count: u8,
    pub tessellator_domain: u8,
    pub tessellator_output_primitive: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DomainStageInfo {
    pub input: Vec<SignatureElement>,
    pub output: Vec<SignatureElement>,
    pub patch_constant_input: Vec<SignatureElement>,
    pub input_control_point_count: u8,
    pub tessellator_domain: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GeometryStageInfo {
    pub input: Vec<SignatureElement>,
    pub output: Vec<SignatureElement>,
    pub input_primitive: u8,
    pub output_topology: u8,
    pub max_vertex_count: u8,
    pub output_stream_mask: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComputeStageInfo {
    pub num_threads: [u32; 3],
    pub group_shared_bytes: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MeshStageInfo {
    pub output: Vec<SignatureElement>,
    pub primitive_output: Vec<SignatureElement>,
    pub num_threads: [u32; 3],
    pub group_shared_bytes: u32,
    pub payload_size: u32,
    pub max_output_vertices: u16,
    pub max_output_primitives: u16,
    pub mesh_output_topology: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AmplificationStageInfo {
    pub num_threads: [u32; 3],
    pub group_shared_bytes: u32,
    pub payload_size: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageExtension {
    RawShaderRef(u32),
    Node(NodeShaderInfo),
    Vertex(VertexStageInfo),
    Pixel(PixelStageInfo),
    Hull(HullStageInfo),
    Domain(DomainStageInfo),
    Geometry(GeometryStageInfo),
    Compute(ComputeStageInfo),
    Mesh(MeshStageInfo),
    Amplification(AmplificationStageInfo),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropertyPayload {
    Flags(u32),
    MatrixConstruction(Vec<u32>),
    ThreadMatrixVectorMultiply(Vec<u32>),
    WaveMatrixMultiply(Vec<u32>),
    GroupMatrixMultiply(Vec<u32>),
    OuterProduct(Vec<u32>),
    AccumulateStore(Vec<u32>),
    Unknown { kind: u32, payload: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtendedProperty {
    pub kind: u32,
    pub payload: PropertyPayload,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatrixOperationShape {
    pub m: u32,
    pub n: u32,
    pub k: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixConstruction {
    pub shapes: Vec<MatrixOperationShape>,
    pub matrix_type: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadMatrixVectorMultiply {
    pub result_type: u8,
    pub matrix_type: u8,
    pub vector_input_type: u8,
    pub flags: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaveMatrixMultiply {
    pub shapes: Vec<MatrixOperationShape>,
    pub accumulator_type: u8,
    pub matrix_a_type: u8,
    pub matrix_b_type: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMatrixMultiply {
    pub shapes: Vec<MatrixOperationShape>,
    pub accumulator_type: u8,
    pub matrix_a_type: u8,
    pub matrix_b_type: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OuterProduct {
    pub result_type: u8,
    pub vector_input_type: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccumulateStore {
    pub accumulator_type: u8,
    pub flags: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinearAlgebraTables {
    pub shapes: Vec<MatrixOperationShape>,
    pub constructions: Vec<MatrixConstruction>,
    pub thread_vector_multiplies: Vec<ThreadMatrixVectorMultiply>,
    pub wave_multiplies: Vec<WaveMatrixMultiply>,
    pub group_multiplies: Vec<GroupMatrixMultiply>,
    pub outer_products: Vec<OuterProduct>,
    pub accumulate_stores: Vec<AccumulateStore>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub unmangled_name: String,
    pub resources: Vec<u32>,
    pub dependencies: Vec<String>,
    pub shader_kind: u32,
    pub payload_size: u32,
    pub attribute_size: u32,
    pub feature_info1: u32,
    pub feature_info2: u32,
    pub shader_stage_flag: u32,
    pub min_shader_target: u32,
    pub min_wave_lane_count: Option<u8>,
    pub max_wave_lane_count: Option<u8>,
    pub shader_flags: Option<u16>,
    pub extension: Option<StageExtension>,
    pub extended_properties: Vec<ExtendedProperty>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubobjectKind {
    StateObjectConfig,
    GlobalRootSignature,
    LocalRootSignature,
    SubobjectToExportsAssociation,
    RaytracingShaderConfig,
    RaytracingPipelineConfig,
    HitGroup,
    RaytracingPipelineConfig1,
    Unknown(u32),
}

impl SubobjectKind {
    fn from_raw(raw: u32) -> Self {
        match raw {
            0 => Self::StateObjectConfig,
            1 => Self::GlobalRootSignature,
            2 => Self::LocalRootSignature,
            8 => Self::SubobjectToExportsAssociation,
            9 => Self::RaytracingShaderConfig,
            10 => Self::RaytracingPipelineConfig,
            11 => Self::HitGroup,
            12 => Self::RaytracingPipelineConfig1,
            other => Self::Unknown(other),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::StateObjectConfig => "state object config",
            Self::GlobalRootSignature => "global root signature",
            Self::LocalRootSignature => "local root signature",
            Self::SubobjectToExportsAssociation => "subobject to exports association",
            Self::RaytracingShaderConfig => "raytracing shader config",
            Self::RaytracingPipelineConfig => "raytracing pipeline config",
            Self::HitGroup => "hit group",
            Self::RaytracingPipelineConfig1 => "raytracing pipeline config1",
            Self::Unknown(_) => "unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubobjectPayload {
    StateObjectConfig {
        flags: u32,
    },
    RootSignature {
        data: Vec<u8>,
    },
    ExportsAssociation {
        subobject: String,
        exports: Vec<String>,
    },
    RaytracingShaderConfig {
        max_payload_size: u32,
        max_attribute_size: u32,
    },
    RaytracingPipelineConfig {
        max_trace_recursion_depth: u32,
    },
    HitGroup {
        hit_group_type: u32,
        any_hit: String,
        closest_hit: String,
        intersection: String,
    },
    RaytracingPipelineConfig1 {
        max_trace_recursion_depth: u32,
        flags: u32,
    },
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subobject {
    pub kind: SubobjectKind,
    pub name: String,
    pub payload: SubobjectPayload,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeData {
    pub resources: Vec<Resource>,
    pub functions: Vec<Function>,
    pub subobjects: Vec<Subobject>,
    pub linear_algebra: LinearAlgebraTables,
}

impl RuntimeData {
    pub fn node_functions(&self) -> impl Iterator<Item = &Function> {
        self.functions
            .iter()
            .filter(|function| function.shader_kind == SHADER_NODE)
    }
}

struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn slice(&self, offset: usize, size: usize) -> Result<&'a [u8]> {
        let end = offset
            .checked_add(size)
            .ok_or(Error::RdatMalformed("RDAT offset overflow"))?;
        self.data
            .get(offset..end)
            .ok_or(Error::RdatMalformed("RDAT is truncated"))
    }

    fn u32(&self, offset: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.slice(offset, 4)?.try_into().expect("four byte slice"),
        ))
    }

    fn u16(&self, offset: usize) -> Result<u16> {
        Ok(u16::from_le_bytes(
            self.slice(offset, 2)?.try_into().expect("two byte slice"),
        ))
    }

    fn u8(&self, offset: usize) -> Result<u8> {
        Ok(self
            .slice(offset, 1)?
            .first()
            .copied()
            .expect("one byte slice"))
    }
}

struct Table {
    count: u32,
    stride: u32,
    offset: usize,
}

struct Tables {
    resource: Option<Table>,
    function: Option<Table>,
    subobject: Option<Table>,
    node_id: Option<Table>,
    node_io_attrib: Option<Table>,
    node_func_attrib: Option<Table>,
    io_node: Option<Table>,
    node_shader_info: Option<Table>,
    signature_element: Option<Table>,
    vs_info: Option<Table>,
    ps_info: Option<Table>,
    hs_info: Option<Table>,
    ds_info: Option<Table>,
    gs_info: Option<Table>,
    cs_info: Option<Table>,
    ms_info: Option<Table>,
    as_info: Option<Table>,
    extended_properties: Option<Table>,
    matrix_shape: Option<Table>,
    matrix_construction: Option<Table>,
    matrix_vector_multiply: Option<Table>,
    wave_matrix_multiply: Option<Table>,
    group_matrix_multiply: Option<Table>,
    outer_product: Option<Table>,
    accumulate_store: Option<Table>,
}

impl Tables {
    fn slot(&mut self, part_type: u32) -> Option<&mut Option<Table>> {
        Some(match part_type {
            PART_RESOURCE_TABLE => &mut self.resource,
            PART_FUNCTION_TABLE => &mut self.function,
            PART_SUBOBJECT_TABLE => &mut self.subobject,
            PART_NODE_ID_TABLE => &mut self.node_id,
            PART_NODE_IO_ATTRIB_TABLE => &mut self.node_io_attrib,
            PART_NODE_FUNC_ATTRIB_TABLE => &mut self.node_func_attrib,
            PART_IO_NODE_TABLE => &mut self.io_node,
            PART_NODE_SHADER_INFO_TABLE => &mut self.node_shader_info,
            PART_SIGNATURE_ELEMENT_TABLE => &mut self.signature_element,
            PART_VS_INFO_TABLE => &mut self.vs_info,
            PART_PS_INFO_TABLE => &mut self.ps_info,
            PART_HS_INFO_TABLE => &mut self.hs_info,
            PART_DS_INFO_TABLE => &mut self.ds_info,
            PART_GS_INFO_TABLE => &mut self.gs_info,
            PART_CS_INFO_TABLE => &mut self.cs_info,
            PART_MS_INFO_TABLE => &mut self.ms_info,
            PART_AS_INFO_TABLE => &mut self.as_info,
            PART_EXTENDED_PROPERTIES_TABLE => &mut self.extended_properties,
            PART_MATRIX_SHAPE_TABLE => &mut self.matrix_shape,
            PART_MATRIX_CONSTRUCTION_TABLE => &mut self.matrix_construction,
            PART_MATRIX_VECTOR_MULTIPLY_TABLE => &mut self.matrix_vector_multiply,
            PART_WAVE_MATRIX_MULTIPLY_TABLE => &mut self.wave_matrix_multiply,
            PART_GROUP_MATRIX_MULTIPLY_TABLE => &mut self.group_matrix_multiply,
            PART_OUTER_PRODUCT_TABLE => &mut self.outer_product,
            PART_ACCUMULATE_STORE_TABLE => &mut self.accumulate_store,
            _ => return None,
        })
    }
}

struct Context<'a> {
    reader: Reader<'a>,
    strings: &'a [u8],
    indices: &'a [u8],
    raw: &'a [u8],
    tables: Tables,
}

impl Context<'_> {
    fn string(&self, offset: u32) -> Result<String> {
        if offset == NULL_REF {
            return Ok(String::new());
        }
        let start =
            usize::try_from(offset).map_err(|_| Error::RdatMalformed("RDAT string offset"))?;
        let rest = self.strings.get(start..).ok_or(Error::RdatMalformed(
            "RDAT string is outside the string buffer",
        ))?;
        let end = rest
            .iter()
            .position(|byte| *byte == 0)
            .ok_or(Error::RdatMalformed("RDAT string is unterminated"))?;
        std::str::from_utf8(&rest[..end])
            .map(str::to_owned)
            .map_err(|_| Error::RdatMalformed("RDAT string is not UTF-8"))
    }

    fn index_row(&self, offset: u32) -> Result<Vec<u32>> {
        if offset == NULL_REF {
            return Ok(Vec::new());
        }
        let base = usize::try_from(offset)
            .map_err(|_| Error::RdatMalformed("RDAT index array offset"))?
            .checked_mul(4)
            .ok_or(Error::RdatMalformed("RDAT index array offset overflow"))?;
        let count = Reader { data: self.indices }.u32(base)? as usize;
        if count > (1 << 20) {
            return Err(Error::RdatMalformed("RDAT index array is implausibly long"));
        }
        let mut values = Vec::with_capacity(count);
        for index in 0..count {
            let element_offset = base
                .checked_add(4)
                .and_then(|start| start.checked_add(index.checked_mul(4)?))
                .ok_or(Error::RdatMalformed("RDAT index array offset overflow"))?;
            values.push(Reader { data: self.indices }.u32(element_offset)?);
        }
        Ok(values)
    }

    fn string_array(&self, offset: u32) -> Result<Vec<String>> {
        let mut strings = Vec::new();
        for reference in self.index_row(offset)? {
            strings.push(self.string(reference)?);
        }
        Ok(strings)
    }

    fn bytes(&self, record: usize, field: usize) -> Result<Vec<u8>> {
        let offset = self.reader.u32(record + field)?;
        let size = self.reader.u32(record + field + 4)? as usize;
        let start =
            usize::try_from(offset).map_err(|_| Error::RdatMalformed("RDAT bytes offset"))?;
        let end = start
            .checked_add(size)
            .ok_or(Error::RdatMalformed("RDAT bytes range overflow"))?;
        Ok(self
            .raw
            .get(start..end)
            .ok_or(Error::RdatMalformed(
                "RDAT bytes range is outside the raw buffer",
            ))?
            .to_vec())
    }

    fn record(&self, table: &Option<Table>, index: u32) -> Result<Option<(usize, u32)>> {
        if index == NULL_REF {
            return Ok(None);
        }
        let Some(table) = table.as_ref() else {
            return Err(Error::RdatMalformed(
                "RDAT record refers to a missing table",
            ));
        };
        if index >= table.count {
            return Err(Error::RdatMalformed(
                "RDAT record reference is outside its table",
            ));
        }
        let offset = table
            .offset
            .checked_add(
                usize::try_from(index)
                    .ok()
                    .and_then(|index| index.checked_mul(table.stride as usize))
                    .ok_or(Error::RdatMalformed("RDAT record offset overflow"))?,
            )
            .ok_or(Error::RdatMalformed("RDAT record offset overflow"))?;
        Ok(Some((offset, table.stride)))
    }

    fn record_array(&self, table: &Option<Table>, array_ref: u32) -> Result<Vec<(usize, u32)>> {
        let mut records = Vec::new();
        for index in self.index_row(array_ref)? {
            if let Some(record) = self.record(table, index)? {
                records.push(record);
            }
        }
        Ok(records)
    }
}

fn need(stride: u32, bytes: u32, what: &'static str) -> Result<()> {
    if stride < bytes {
        return Err(Error::RdatMalformed(what));
    }
    Ok(())
}

fn parse_resource(context: &Context, record: usize, stride: u32) -> Result<Resource> {
    need(stride, 32, "RDAT resource record stride is too small")?;
    Ok(Resource {
        class: context.reader.u32(record)?,
        kind: context.reader.u32(record + 4)?,
        id: context.reader.u32(record + 8)?,
        space: context.reader.u32(record + 12)?,
        lower_bound: context.reader.u32(record + 16)?,
        upper_bound: context.reader.u32(record + 20)?,
        name: context.string(context.reader.u32(record + 24)?)?,
        flags: context.reader.u32(record + 28)?,
    })
}

fn parse_node_id(context: &Context, record: usize, stride: u32) -> Result<NodeId> {
    need(stride, 8, "RDAT node id record stride is too small")?;
    Ok(NodeId {
        name: context.string(context.reader.u32(record)?)?,
        index: context.reader.u32(record + 4)?,
    })
}

fn node_id_ref(context: &Context, index: u32) -> Result<NodeId> {
    let Some((record, stride)) = context.record(&context.tables.node_id, index)? else {
        return Err(Error::RdatMalformed("RDAT node id reference is null"));
    };
    parse_node_id(context, record, stride)
}

fn parse_func_attrib(context: &Context, record: usize, stride: u32) -> Result<FuncAttrib> {
    need(
        stride,
        8,
        "RDAT node function attribute stride is too small",
    )?;
    let kind = context.reader.u32(record)?;
    let payload = context.reader.u32(record + 4)?;
    Ok(match kind {
        FUNC_ATTRIB_ID => FuncAttrib::Id(node_id_ref(context, payload)?),
        FUNC_ATTRIB_NUM_THREADS => FuncAttrib::NumThreads(context.index_row(payload)?),
        FUNC_ATTRIB_SHARE_INPUT_OF => FuncAttrib::ShareInputOf(node_id_ref(context, payload)?),
        FUNC_ATTRIB_DISPATCH_GRID => FuncAttrib::DispatchGrid(context.index_row(payload)?),
        FUNC_ATTRIB_MAX_RECURSION_DEPTH => FuncAttrib::MaxRecursionDepth(payload),
        FUNC_ATTRIB_LOCAL_ROOT_ARGUMENTS_TABLE_INDEX => {
            FuncAttrib::LocalRootArgumentsTableIndex(payload)
        }
        FUNC_ATTRIB_MAX_DISPATCH_GRID => FuncAttrib::MaxDispatchGrid(context.index_row(payload)?),
        other => FuncAttrib::Unknown { kind: other },
    })
}

fn parse_io_attrib(context: &Context, record: usize, stride: u32) -> Result<IoAttrib> {
    need(stride, 8, "RDAT node io attribute stride is too small")?;
    let kind = context.reader.u32(record)?;
    let payload = context.reader.u32(record + 4)?;
    Ok(match kind {
        IO_ATTRIB_OUTPUT_ID => IoAttrib::OutputId(node_id_ref(context, payload)?),
        IO_ATTRIB_MAX_RECORDS => IoAttrib::MaxRecords(payload),
        IO_ATTRIB_MAX_RECORDS_SHARED_WITH => IoAttrib::MaxRecordsSharedWith(payload),
        IO_ATTRIB_RECORD_SIZE_IN_BYTES => IoAttrib::RecordSizeInBytes(payload),
        IO_ATTRIB_RECORD_DISPATCH_GRID => IoAttrib::RecordDispatchGrid(RecordDispatchGrid {
            byte_offset: context.reader.u16(record + 4)?,
            num_components: (context.reader.u16(record + 6)? & 0x3) as u8,
            component_type: context.reader.u16(record + 6)? >> 2,
        }),
        IO_ATTRIB_OUTPUT_ARRAY_SIZE => IoAttrib::OutputArraySize(payload),
        IO_ATTRIB_ALLOW_SPARSE_NODES => IoAttrib::AllowSparseNodes(payload),
        IO_ATTRIB_RECORD_ALIGNMENT_IN_BYTES => IoAttrib::RecordAlignmentInBytes(payload),
        other => IoAttrib::Unknown { kind: other },
    })
}

fn parse_io_node(context: &Context, record: usize, stride: u32) -> Result<IoNode> {
    need(stride, 8, "RDAT io node record stride is too small")?;
    let flags_and_kind = context.reader.u32(record)?;
    let array_ref = context.reader.u32(record + 4)?;
    let mut attributes = Vec::new();
    for (record, stride) in context.record_array(&context.tables.node_io_attrib, array_ref)? {
        attributes.push(parse_io_attrib(context, record, stride)?);
    }
    Ok(IoNode {
        kind: flags_and_kind & 0x7f,
        coherent: flags_and_kind & 0x200 != 0,
        track_rw_input_sharing: flags_and_kind & 0x100 != 0,
        attributes,
    })
}

fn parse_node_info(context: &Context, record: usize, stride: u32) -> Result<NodeShaderInfo> {
    need(stride, 20, "RDAT node shader info stride is too small")?;
    let launch_type = context.reader.u32(record)?;
    let group_shared_bytes = context.reader.u32(record + 4)?;
    let attrib_ref = context.reader.u32(record + 8)?;
    let outputs_ref = context.reader.u32(record + 12)?;
    let inputs_ref = context.reader.u32(record + 16)?;
    let mut attributes = Vec::new();
    for (record, stride) in context.record_array(&context.tables.node_func_attrib, attrib_ref)? {
        attributes.push(parse_func_attrib(context, record, stride)?);
    }
    let mut outputs = Vec::new();
    for (record, stride) in context.record_array(&context.tables.io_node, outputs_ref)? {
        outputs.push(parse_io_node(context, record, stride)?);
    }
    let mut inputs = Vec::new();
    for (record, stride) in context.record_array(&context.tables.io_node, inputs_ref)? {
        inputs.push(parse_io_node(context, record, stride)?);
    }
    Ok(NodeShaderInfo {
        launch_type,
        group_shared_bytes,
        attributes,
        outputs,
        inputs,
    })
}

fn parse_signature_element(
    context: &Context,
    record: usize,
    stride: u32,
) -> Result<SignatureElement> {
    need(stride, 12, "RDAT signature element stride is too small")?;
    let cols_and_stream = context.reader.u8(record + 12)?;
    let usage_and_mask = context.reader.u8(record + 13)?;
    Ok(SignatureElement {
        semantic_name: context.string(context.reader.u32(record)?)?,
        semantic_indices: context.index_row(context.reader.u32(record + 4)?)?,
        semantic_kind: context.reader.u8(record + 8)?,
        component_type: context.reader.u8(record + 9)?,
        interpolation_mode: context.reader.u8(record + 10)?,
        start_row: context.reader.u8(record + 11)?,
        columns: (cols_and_stream & 3) + 1,
        start_column: (cols_and_stream >> 2) & 3,
        output_stream: (cols_and_stream >> 4) & 3,
        usage_mask: usage_and_mask & 0xf,
        dynamic_index_mask: (usage_and_mask >> 4) & 0xf,
    })
}

fn signature_array(context: &Context, array_ref: u32) -> Result<Vec<SignatureElement>> {
    if array_ref == NULL_REF {
        return Ok(Vec::new());
    }
    let mut elements = Vec::new();
    for (record, stride) in context.record_array(&context.tables.signature_element, array_ref)? {
        elements.push(parse_signature_element(context, record, stride)?);
    }
    Ok(elements)
}

fn num_threads_of(values: Vec<u32>) -> [u32; 3] {
    [
        values.first().copied().unwrap_or(1),
        values.get(1).copied().unwrap_or(1),
        values.get(2).copied().unwrap_or(1),
    ]
}

fn parse_vs_info(context: &Context, record: usize, stride: u32) -> Result<VertexStageInfo> {
    need(stride, 16, "RDAT vertex shader info stride is too small")?;
    Ok(VertexStageInfo {
        input: signature_array(context, context.reader.u32(record)?)?,
        output: signature_array(context, context.reader.u32(record + 4)?)?,
        view_id_output_mask: context.bytes(record, 8)?,
    })
}

fn parse_ps_info(context: &Context, record: usize, stride: u32) -> Result<PixelStageInfo> {
    need(stride, 8, "RDAT pixel shader info stride is too small")?;
    Ok(PixelStageInfo {
        input: signature_array(context, context.reader.u32(record)?)?,
        output: signature_array(context, context.reader.u32(record + 4)?)?,
    })
}

fn parse_hs_info(context: &Context, record: usize, stride: u32) -> Result<HullStageInfo> {
    need(stride, 36, "RDAT hull shader info stride is too small")?;
    Ok(HullStageInfo {
        input: signature_array(context, context.reader.u32(record)?)?,
        output: signature_array(context, context.reader.u32(record + 4)?)?,
        patch_constant_output: signature_array(context, context.reader.u32(record + 8)?)?,
        input_control_point_count: context.reader.u8(record + 32)?,
        output_control_point_count: context.reader.u8(record + 33)?,
        tessellator_domain: context.reader.u8(record + 34)?,
        tessellator_output_primitive: context.reader.u8(record + 35)?,
    })
}

fn parse_ds_info(context: &Context, record: usize, stride: u32) -> Result<DomainStageInfo> {
    need(stride, 34, "RDAT domain shader info stride is too small")?;
    Ok(DomainStageInfo {
        input: signature_array(context, context.reader.u32(record)?)?,
        output: signature_array(context, context.reader.u32(record + 4)?)?,
        patch_constant_input: signature_array(context, context.reader.u32(record + 8)?)?,
        input_control_point_count: context.reader.u8(record + 32)?,
        tessellator_domain: context.reader.u8(record + 33)?,
    })
}

fn parse_gs_info(context: &Context, record: usize, stride: u32) -> Result<GeometryStageInfo> {
    need(stride, 24, "RDAT geometry shader info stride is too small")?;
    Ok(GeometryStageInfo {
        input: signature_array(context, context.reader.u32(record)?)?,
        output: signature_array(context, context.reader.u32(record + 4)?)?,
        input_primitive: context.reader.u8(record + 20)?,
        output_topology: context.reader.u8(record + 21)?,
        max_vertex_count: context.reader.u8(record + 22)?,
        output_stream_mask: context.reader.u8(record + 23)?,
    })
}

fn parse_cs_info(context: &Context, record: usize, stride: u32) -> Result<ComputeStageInfo> {
    need(stride, 8, "RDAT compute shader info stride is too small")?;
    Ok(ComputeStageInfo {
        num_threads: num_threads_of(context.index_row(context.reader.u32(record)?)?),
        group_shared_bytes: context.reader.u32(record + 4)?,
    })
}

fn parse_ms_info(context: &Context, record: usize, stride: u32) -> Result<MeshStageInfo> {
    need(stride, 49, "RDAT mesh shader info stride is too small")?;
    Ok(MeshStageInfo {
        output: signature_array(context, context.reader.u32(record)?)?,
        primitive_output: signature_array(context, context.reader.u32(record + 4)?)?,
        num_threads: num_threads_of(context.index_row(context.reader.u32(record + 24)?)?),
        group_shared_bytes: context.reader.u32(record + 28)?,
        payload_size: context.reader.u32(record + 36)?,
        max_output_vertices: context.reader.u16(record + 40)?,
        max_output_primitives: context.reader.u16(record + 42)?,
        mesh_output_topology: context.reader.u8(record + 44)?,
    })
}

fn parse_as_info(context: &Context, record: usize, stride: u32) -> Result<AmplificationStageInfo> {
    need(
        stride,
        12,
        "RDAT amplification shader info stride is too small",
    )?;
    Ok(AmplificationStageInfo {
        num_threads: num_threads_of(context.index_row(context.reader.u32(record)?)?),
        group_shared_bytes: context.reader.u32(record + 4)?,
        payload_size: context.reader.u32(record + 8)?,
    })
}

fn stage_extension(
    context: &Context,
    shader_kind: u32,
    reference: u32,
) -> Result<Option<StageExtension>> {
    if reference == NULL_REF {
        return Ok(None);
    }
    Ok(match shader_kind {
        SHADER_INVALID => {
            let _ = reference;
            Some(StageExtension::RawShaderRef(reference))
        }
        SHADER_NODE => {
            let Some((record, stride)) =
                context.record(&context.tables.node_shader_info, reference)?
            else {
                return Ok(None);
            };
            Some(StageExtension::Node(parse_node_info(
                context, record, stride,
            )?))
        }
        SHADER_VERTEX => {
            let Some((record, stride)) = context.record(&context.tables.vs_info, reference)? else {
                return Ok(None);
            };
            Some(StageExtension::Vertex(parse_vs_info(
                context, record, stride,
            )?))
        }
        SHADER_PIXEL => {
            let Some((record, stride)) = context.record(&context.tables.ps_info, reference)? else {
                return Ok(None);
            };
            Some(StageExtension::Pixel(parse_ps_info(
                context, record, stride,
            )?))
        }
        SHADER_HULL => {
            let Some((record, stride)) = context.record(&context.tables.hs_info, reference)? else {
                return Ok(None);
            };
            Some(StageExtension::Hull(parse_hs_info(
                context, record, stride,
            )?))
        }
        SHADER_DOMAIN => {
            let Some((record, stride)) = context.record(&context.tables.ds_info, reference)? else {
                return Ok(None);
            };
            Some(StageExtension::Domain(parse_ds_info(
                context, record, stride,
            )?))
        }
        SHADER_GEOMETRY => {
            let Some((record, stride)) = context.record(&context.tables.gs_info, reference)? else {
                return Ok(None);
            };
            Some(StageExtension::Geometry(parse_gs_info(
                context, record, stride,
            )?))
        }
        SHADER_COMPUTE => {
            let Some((record, stride)) = context.record(&context.tables.cs_info, reference)? else {
                return Ok(None);
            };
            Some(StageExtension::Compute(parse_cs_info(
                context, record, stride,
            )?))
        }
        SHADER_MESH => {
            let Some((record, stride)) = context.record(&context.tables.ms_info, reference)? else {
                return Ok(None);
            };
            Some(StageExtension::Mesh(parse_ms_info(
                context, record, stride,
            )?))
        }
        SHADER_AMPLIFICATION => {
            let Some((record, stride)) = context.record(&context.tables.as_info, reference)? else {
                return Ok(None);
            };
            Some(StageExtension::Amplification(parse_as_info(
                context, record, stride,
            )?))
        }
        _ => None,
    })
}

fn parse_property(context: &Context, record: usize, stride: u32) -> Result<ExtendedProperty> {
    need(
        stride,
        8,
        "RDAT extended function property stride is too small",
    )?;
    let kind = context.reader.u32(record)?;
    let payload = context.reader.u32(record + 4)?;
    let payload = match kind {
        PROPERTY_FLAGS => PropertyPayload::Flags(payload),
        PROPERTY_MATRIX_CONSTRUCTION => {
            PropertyPayload::MatrixConstruction(context.index_row(payload)?)
        }
        PROPERTY_THREAD_MATRIX_VECTOR_MULTIPLY => {
            PropertyPayload::ThreadMatrixVectorMultiply(context.index_row(payload)?)
        }
        PROPERTY_WAVE_MATRIX_MULTIPLY => {
            PropertyPayload::WaveMatrixMultiply(context.index_row(payload)?)
        }
        PROPERTY_GROUP_MATRIX_MULTIPLY => {
            PropertyPayload::GroupMatrixMultiply(context.index_row(payload)?)
        }
        PROPERTY_OUTER_PRODUCT => PropertyPayload::OuterProduct(context.index_row(payload)?),
        PROPERTY_ACCUMULATE_STORE => PropertyPayload::AccumulateStore(context.index_row(payload)?),
        other => PropertyPayload::Unknown {
            kind: other,
            payload,
        },
    };
    Ok(ExtendedProperty { kind, payload })
}

fn parse_function(context: &Context, record: usize, stride: u32) -> Result<Function> {
    need(stride, 44, "RDAT function record stride is too small")?;
    let shader_kind = context.reader.u32(record + 16)?;
    let mut min_wave_lane_count = None;
    let mut max_wave_lane_count = None;
    let mut shader_flags = None;
    let mut extension = None;
    let mut extended_properties = Vec::new();
    if stride >= 52 {
        let reference = context.reader.u32(record + 48)?;
        min_wave_lane_count = Some(context.reader.u8(record + 44)?);
        max_wave_lane_count = Some(context.reader.u8(record + 45)?);
        shader_flags = Some(context.reader.u16(record + 46)?);
        extension = stage_extension(context, shader_kind, reference)?;
    }
    if stride >= 56 {
        for (record, stride) in context.record_array(
            &context.tables.extended_properties,
            context.reader.u32(record + 52)?,
        )? {
            extended_properties.push(parse_property(context, record, stride)?);
        }
    }
    Ok(Function {
        name: context.string(context.reader.u32(record)?)?,
        unmangled_name: context.string(context.reader.u32(record + 4)?)?,
        resources: context.index_row(context.reader.u32(record + 8)?)?,
        dependencies: context.string_array(context.reader.u32(record + 12)?)?,
        shader_kind,
        payload_size: context.reader.u32(record + 20)?,
        attribute_size: context.reader.u32(record + 24)?,
        feature_info1: context.reader.u32(record + 28)?,
        feature_info2: context.reader.u32(record + 32)?,
        shader_stage_flag: context.reader.u32(record + 36)?,
        min_shader_target: context.reader.u32(record + 40)?,
        min_wave_lane_count,
        max_wave_lane_count,
        shader_flags,
        extension,
        extended_properties,
    })
}

fn parse_subobject(context: &Context, record: usize, stride: u32) -> Result<Subobject> {
    need(stride, 12, "RDAT subobject record stride is too small")?;
    let kind = SubobjectKind::from_raw(context.reader.u32(record)?);
    let name = context.string(context.reader.u32(record + 4)?)?;
    let payload = match kind {
        SubobjectKind::StateObjectConfig => {
            need(stride, 12, "RDAT state object config stride is too small")?;
            SubobjectPayload::StateObjectConfig {
                flags: context.reader.u32(record + 8)?,
            }
        }
        SubobjectKind::GlobalRootSignature | SubobjectKind::LocalRootSignature => {
            need(stride, 16, "RDAT root signature stride is too small")?;
            SubobjectPayload::RootSignature {
                data: context.bytes(record, 8)?,
            }
        }
        SubobjectKind::SubobjectToExportsAssociation => {
            need(stride, 16, "RDAT exports association stride is too small")?;
            SubobjectPayload::ExportsAssociation {
                subobject: context.string(context.reader.u32(record + 8)?)?,
                exports: context.string_array(context.reader.u32(record + 12)?)?,
            }
        }
        SubobjectKind::RaytracingShaderConfig => {
            need(
                stride,
                16,
                "RDAT raytracing shader config stride is too small",
            )?;
            SubobjectPayload::RaytracingShaderConfig {
                max_payload_size: context.reader.u32(record + 8)?,
                max_attribute_size: context.reader.u32(record + 12)?,
            }
        }
        SubobjectKind::RaytracingPipelineConfig => {
            need(
                stride,
                12,
                "RDAT raytracing pipeline config stride is too small",
            )?;
            SubobjectPayload::RaytracingPipelineConfig {
                max_trace_recursion_depth: context.reader.u32(record + 8)?,
            }
        }
        SubobjectKind::HitGroup => {
            need(stride, 24, "RDAT hit group stride is too small")?;
            SubobjectPayload::HitGroup {
                hit_group_type: context.reader.u32(record + 8)?,
                any_hit: context.string(context.reader.u32(record + 12)?)?,
                closest_hit: context.string(context.reader.u32(record + 16)?)?,
                intersection: context.string(context.reader.u32(record + 20)?)?,
            }
        }
        SubobjectKind::RaytracingPipelineConfig1 => {
            need(
                stride,
                16,
                "RDAT raytracing pipeline config1 stride is too small",
            )?;
            SubobjectPayload::RaytracingPipelineConfig1 {
                max_trace_recursion_depth: context.reader.u32(record + 8)?,
                flags: context.reader.u32(record + 12)?,
            }
        }
        SubobjectKind::Unknown(_) => SubobjectPayload::Unknown,
    };
    Ok(Subobject {
        kind,
        name,
        payload,
    })
}

fn parse_shape(context: &Context, record: usize, stride: u32) -> Result<MatrixOperationShape> {
    need(
        stride,
        12,
        "RDAT matrix operation shape stride is too small",
    )?;
    Ok(MatrixOperationShape {
        m: context.reader.u32(record)?,
        n: context.reader.u32(record + 4)?,
        k: context.reader.u32(record + 8)?,
    })
}

fn shape_array(context: &Context, array_ref: u32) -> Result<Vec<MatrixOperationShape>> {
    if array_ref == NULL_REF {
        return Ok(Vec::new());
    }
    let mut shapes = Vec::new();
    for (record, stride) in context.record_array(&context.tables.matrix_shape, array_ref)? {
        shapes.push(parse_shape(context, record, stride)?);
    }
    Ok(shapes)
}

fn parse_matrix_tables(context: &Context, output: &mut LinearAlgebraTables) -> Result<()> {
    if let Some(table) = context.tables.matrix_shape.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            output
                .shapes
                .push(parse_shape(context, record, table.stride)?);
        }
    }
    if let Some(table) = context.tables.matrix_construction.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            need(
                table.stride,
                8,
                "RDAT matrix construction stride is too small",
            )?;
            output.constructions.push(MatrixConstruction {
                shapes: shape_array(context, context.reader.u32(record)?)?,
                matrix_type: context.reader.u8(record + 4)?,
            });
        }
    }
    if let Some(table) = context.tables.matrix_vector_multiply.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            need(
                table.stride,
                4,
                "RDAT thread matrix vector multiply stride is too small",
            )?;
            output
                .thread_vector_multiplies
                .push(ThreadMatrixVectorMultiply {
                    result_type: context.reader.u8(record)?,
                    matrix_type: context.reader.u8(record + 1)?,
                    vector_input_type: context.reader.u8(record + 2)?,
                    flags: context.reader.u8(record + 3)?,
                });
        }
    }
    if let Some(table) = context.tables.wave_matrix_multiply.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            need(
                table.stride,
                8,
                "RDAT wave matrix multiply stride is too small",
            )?;
            output.wave_multiplies.push(WaveMatrixMultiply {
                shapes: shape_array(context, context.reader.u32(record)?)?,
                accumulator_type: context.reader.u8(record + 4)?,
                matrix_a_type: context.reader.u8(record + 5)?,
                matrix_b_type: context.reader.u8(record + 6)?,
            });
        }
    }
    if let Some(table) = context.tables.group_matrix_multiply.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            need(
                table.stride,
                8,
                "RDAT group matrix multiply stride is too small",
            )?;
            output.group_multiplies.push(GroupMatrixMultiply {
                shapes: shape_array(context, context.reader.u32(record)?)?,
                accumulator_type: context.reader.u8(record + 4)?,
                matrix_a_type: context.reader.u8(record + 5)?,
                matrix_b_type: context.reader.u8(record + 6)?,
            });
        }
    }
    if let Some(table) = context.tables.outer_product.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            need(table.stride, 4, "RDAT outer product stride is too small")?;
            output.outer_products.push(OuterProduct {
                result_type: context.reader.u8(record)?,
                vector_input_type: context.reader.u8(record + 1)?,
            });
        }
    }
    if let Some(table) = context.tables.accumulate_store.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            need(table.stride, 4, "RDAT accumulate store stride is too small")?;
            output.accumulate_stores.push(AccumulateStore {
                accumulator_type: context.reader.u8(record)?,
                flags: context.reader.u8(record + 1)?,
            });
        }
    }
    Ok(())
}

pub fn parse(data: &[u8]) -> Result<RuntimeData> {
    let reader = Reader { data };
    let version = reader.u32(0)?;
    if version < VERSION_1_0 {
        return Err(Error::RdatMalformed("RDAT version is unsupported"));
    }
    let part_count = reader.u32(4)?;
    if part_count > MAX_PARTS {
        return Err(Error::RdatMalformed("RDAT part count is implausible"));
    }
    let mut strings: &[u8] = &[];
    let mut indices: &[u8] = &[];
    let mut raw: &[u8] = &[];
    let mut tables = Tables {
        resource: None,
        function: None,
        subobject: None,
        node_id: None,
        node_io_attrib: None,
        node_func_attrib: None,
        io_node: None,
        node_shader_info: None,
        signature_element: None,
        vs_info: None,
        ps_info: None,
        hs_info: None,
        ds_info: None,
        gs_info: None,
        cs_info: None,
        ms_info: None,
        as_info: None,
        extended_properties: None,
        matrix_shape: None,
        matrix_construction: None,
        matrix_vector_multiply: None,
        wave_matrix_multiply: None,
        group_matrix_multiply: None,
        outer_product: None,
        accumulate_store: None,
    };
    for index in 0..part_count {
        let part_offset = reader.u32(
            8 + usize::try_from(index).map_err(|_| Error::RdatMalformed("RDAT part index"))? * 4,
        )? as usize;
        let part_type = reader.u32(part_offset)?;
        let size = reader.u32(part_offset + 4)? as usize;
        if size > 1 << 28 {
            return Err(Error::RdatMalformed("RDAT part size is implausible"));
        }
        let body = reader.slice(part_offset + 8, size)?;
        match part_type {
            PART_STRING_BUFFER => strings = body,
            PART_INDEX_ARRAYS => indices = body,
            PART_RAW_BYTES => raw = body,
            _ => {
                let count = Reader { data: body }.u32(0)?;
                let stride = Reader { data: body }.u32(4)?;
                if count > MAX_RECORDS {
                    return Err(Error::RdatMalformed("RDAT record count is implausible"));
                }
                if stride == 0 || stride % 4 != 0 {
                    return Err(Error::RdatMalformed("RDAT record stride is invalid"));
                }
                let total = u64::from(count)
                    .checked_mul(u64::from(stride))
                    .and_then(|total| usize::try_from(total).ok())
                    .ok_or(Error::RdatMalformed("RDAT table size overflow"))?;
                if body.len() < 8usize.saturating_add(total) {
                    return Err(Error::RdatMalformed("RDAT table is truncated"));
                }
                let table = Table {
                    count,
                    stride,
                    offset: part_offset + 16,
                };
                if let Some(slot) = tables.slot(part_type) {
                    *slot = Some(table);
                }
            }
        }
    }
    let context = Context {
        reader,
        strings,
        indices,
        raw,
        tables,
    };
    let mut output = RuntimeData::default();
    if let Some(table) = context.tables.resource.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            output
                .resources
                .push(parse_resource(&context, record, table.stride)?);
        }
    }
    parse_matrix_tables(&context, &mut output.linear_algebra)?;
    if let Some(table) = context.tables.function.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            output
                .functions
                .push(parse_function(&context, record, table.stride)?);
        }
    }
    if let Some(table) = context.tables.subobject.as_ref() {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            output
                .subobjects
                .push(parse_subobject(&context, record, table.stride)?);
        }
    }
    Ok(output)
}
