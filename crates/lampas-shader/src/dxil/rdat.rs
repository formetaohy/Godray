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
}

struct Table {
    count: u32,
    stride: u32,
    offset: usize,
}

struct Context<'a> {
    reader: Reader<'a>,
    strings: &'a [u8],
    indices: &'a [u8],
    raw: &'a [u8],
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

fn parse_function(context: &Context, record: usize, stride: u32) -> Result<Function> {
    need(stride, 44, "RDAT function record stride is too small")?;
    Ok(Function {
        name: context.string(context.reader.u32(record)?)?,
        unmangled_name: context.string(context.reader.u32(record + 4)?)?,
        resources: context.index_row(context.reader.u32(record + 8)?)?,
        dependencies: context.string_array(context.reader.u32(record + 12)?)?,
        shader_kind: context.reader.u32(record + 16)?,
        payload_size: context.reader.u32(record + 20)?,
        attribute_size: context.reader.u32(record + 24)?,
        feature_info1: context.reader.u32(record + 28)?,
        feature_info2: context.reader.u32(record + 32)?,
        shader_stage_flag: context.reader.u32(record + 36)?,
        min_shader_target: context.reader.u32(record + 40)?,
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
    let mut resource_table: Option<Table> = None;
    let mut function_table: Option<Table> = None;
    let mut subobject_table: Option<Table> = None;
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
            PART_RESOURCE_TABLE | PART_FUNCTION_TABLE | PART_SUBOBJECT_TABLE => {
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
                match part_type {
                    PART_RESOURCE_TABLE => resource_table = Some(table),
                    PART_FUNCTION_TABLE => function_table = Some(table),
                    _ => subobject_table = Some(table),
                }
            }
            _ => {}
        }
    }
    let context = Context {
        reader,
        strings,
        indices,
        raw,
    };
    let mut output = RuntimeData::default();
    if let Some(table) = resource_table {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            output
                .resources
                .push(parse_resource(&context, record, table.stride)?);
        }
    }
    if let Some(table) = function_table {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            output
                .functions
                .push(parse_function(&context, record, table.stride)?);
        }
    }
    if let Some(table) = subobject_table {
        for row in 0..table.count {
            let record = table.offset + (row as usize) * (table.stride as usize);
            output
                .subobjects
                .push(parse_subobject(&context, record, table.stride)?);
        }
    }
    Ok(output)
}
