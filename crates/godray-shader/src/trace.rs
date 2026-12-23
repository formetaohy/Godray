use std::collections::{BTreeMap, HashMap};

use godray_core::ObjectId;
use rspirv::binary::Disassemble;
use rspirv::dr::{Block, Instruction, Operand};
use rspirv::spirv::{
    BuiltIn, Decoration, ExecutionModel, GroupOperation, MemoryAccess, MemorySemantics, Op, Scope,
    SelectionControl, StorageClass, Word,
};

use crate::error::{Error, Result};
use crate::rewrite::{
    DecorationIndex, EditModule, TypeIndex, TypeNode, emit_address_spec_constant, inst,
    prepare_physical_module, resolve_instrument_spec_id,
};

pub const RECORD_BYTES: u32 = 64;
pub const RECORD_WORDS: u32 = RECORD_BYTES / 4;
pub const PAYLOAD_WORD: u32 = 2;
pub const MAX_PAYLOAD_WORDS: u32 = RECORD_WORDS - PAYLOAD_WORD;
pub const INVOCATION_WORD: u32 = 1;
pub const BARRIER_TAG: u32 = u32::MAX - 1;
pub const MAX_CAPACITY: u32 = 1 << 20;
const SENTINEL: u32 = u32::MAX;

pub const fn invocation_wire(index: u32) -> u32 {
    index.wrapping_add(1)
}

pub fn decode_invocation(word: u32) -> Option<u32> {
    (word != 0 && word != SENTINEL).then(|| word - 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceStage {
    Vertex,
    TessellationControl,
    TessellationEvaluation,
    Geometry,
    Fragment,
    Compute,
    Task,
    Mesh,
    Object,
    Tile,
    RayGeneration,
    Intersection,
    AnyHit,
    ClosestHit,
    Miss,
    Callable,
}

impl TraceStage {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Vertex => "vertex",
            Self::TessellationControl => "tessellation-control",
            Self::TessellationEvaluation => "tessellation-evaluation",
            Self::Geometry => "geometry",
            Self::Fragment => "fragment",
            Self::Compute => "compute",
            Self::Task => "task",
            Self::Mesh => "mesh",
            Self::Object => "object",
            Self::Tile => "tile",
            Self::RayGeneration => "ray-generation",
            Self::Intersection => "intersection",
            Self::AnyHit => "any-hit",
            Self::ClosestHit => "closest-hit",
            Self::Miss => "miss",
            Self::Callable => "callable",
        }
    }

    pub const fn shader_stage(self) -> crate::reflect::ShaderStage {
        match self {
            Self::Vertex => crate::reflect::ShaderStage::Vertex,
            Self::TessellationControl => crate::reflect::ShaderStage::TessellationControl,
            Self::TessellationEvaluation => crate::reflect::ShaderStage::TessellationEvaluation,
            Self::Geometry => crate::reflect::ShaderStage::Geometry,
            Self::Fragment => crate::reflect::ShaderStage::Fragment,
            Self::Compute => crate::reflect::ShaderStage::Compute,
            Self::Task => crate::reflect::ShaderStage::Task,
            Self::Mesh => crate::reflect::ShaderStage::Mesh,
            Self::Object => crate::reflect::ShaderStage::Object,
            Self::Tile => crate::reflect::ShaderStage::Tile,
            Self::RayGeneration => crate::reflect::ShaderStage::RayGeneration,
            Self::Intersection => crate::reflect::ShaderStage::Intersection,
            Self::AnyHit => crate::reflect::ShaderStage::AnyHit,
            Self::ClosestHit => crate::reflect::ShaderStage::ClosestHit,
            Self::Miss => crate::reflect::ShaderStage::Miss,
            Self::Callable => crate::reflect::ShaderStage::Callable,
        }
    }

    pub const fn is_ray_tracing(self) -> bool {
        matches!(
            self,
            Self::RayGeneration
                | Self::Intersection
                | Self::AnyHit
                | Self::ClosestHit
                | Self::Miss
                | Self::Callable
        )
    }

    const fn execution_models(self) -> &'static [ExecutionModel] {
        match self {
            Self::Vertex => &[ExecutionModel::Vertex],
            Self::TessellationControl => &[ExecutionModel::TessellationControl],
            Self::TessellationEvaluation => &[ExecutionModel::TessellationEvaluation],
            Self::Geometry => &[ExecutionModel::Geometry],
            Self::Fragment => &[ExecutionModel::Fragment],
            Self::Compute => &[ExecutionModel::GLCompute],
            Self::Task => &[ExecutionModel::TaskNV, ExecutionModel::TaskEXT],
            Self::Mesh => &[ExecutionModel::MeshNV, ExecutionModel::MeshEXT],
            Self::Object | Self::Tile => &[],
            Self::RayGeneration => &[ExecutionModel::RayGenerationKHR],
            Self::Intersection => &[ExecutionModel::IntersectionKHR],
            Self::AnyHit => &[ExecutionModel::AnyHitKHR],
            Self::ClosestHit => &[ExecutionModel::ClosestHitKHR],
            Self::Miss => &[ExecutionModel::MissKHR],
            Self::Callable => &[ExecutionModel::CallableKHR],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Invocation {
    Vertex {
        vertex: u32,
        instance: u32,
    },
    TessellationControl {
        patch: u32,
        vertex: u32,
    },
    TessellationEvaluation {
        patch: u32,
        coord: [f32; 3],
    },
    Geometry {
        primitive: u32,
        invocation: u32,
    },
    Fragment {
        x: u32,
        y: u32,
    },
    Compute {
        x: u32,
        y: u32,
        z: u32,
    },
    Task {
        x: u32,
        y: u32,
        z: u32,
    },
    Mesh {
        x: u32,
        y: u32,
        z: u32,
    },
    Object {
        x: u32,
        y: u32,
        z: u32,
    },
    Tile {
        x: u32,
        y: u32,
        z: u32,
    },
    Ray {
        stage: TraceStage,
        x: u32,
        y: u32,
        z: u32,
    },
}

impl Invocation {
    pub const fn stage(self) -> TraceStage {
        match self {
            Self::Vertex { .. } => TraceStage::Vertex,
            Self::TessellationControl { .. } => TraceStage::TessellationControl,
            Self::TessellationEvaluation { .. } => TraceStage::TessellationEvaluation,
            Self::Geometry { .. } => TraceStage::Geometry,
            Self::Fragment { .. } => TraceStage::Fragment,
            Self::Compute { .. } => TraceStage::Compute,
            Self::Task { .. } => TraceStage::Task,
            Self::Mesh { .. } => TraceStage::Mesh,
            Self::Object { .. } => TraceStage::Object,
            Self::Tile { .. } => TraceStage::Tile,
            Self::Ray { stage, .. } => stage,
        }
    }

    pub fn describe(self) -> String {
        match self {
            Self::Vertex { vertex, instance } => {
                format!("vertex {vertex} instance {instance}")
            }
            Self::TessellationControl { patch, vertex } => {
                format!("patch {patch} vertex {vertex}")
            }
            Self::TessellationEvaluation { patch, coord } => {
                format!(
                    "patch {patch} tess {}, {}, {}",
                    coord[0], coord[1], coord[2]
                )
            }
            Self::Geometry {
                primitive,
                invocation,
            } => format!("primitive {primitive} invocation {invocation}"),
            Self::Fragment { x, y } => format!("pixel {x},{y}"),
            Self::Compute { x, y, z }
            | Self::Task { x, y, z }
            | Self::Mesh { x, y, z }
            | Self::Object { x, y, z }
            | Self::Tile { x, y, z } => {
                format!("global {x},{y},{z}")
            }
            Self::Ray { stage, x, y, z, .. } => format!("{} launch {x},{y},{z}", stage.name()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarKind {
    Bool,
    Int16,
    Uint16,
    Int32,
    Uint32,
    Int64,
    Uint64,
    Float16,
    Float32,
    Float64,
    BFloat16,
    Float8E4M3,
    Float8E5M2,
    Float6E2M3,
    Float6E3M2,
    Float4E2M1,
    Float8E8M0,
    MxInt8,
}

impl ScalarKind {
    pub fn from_encoding(encoding: crate::interface::FloatEncoding, width: u32) -> Self {
        match encoding {
            crate::interface::FloatEncoding::Ieee => match width {
                16 => Self::Float16,
                64 => Self::Float64,
                _ => Self::Float32,
            },
            crate::interface::FloatEncoding::BFloat16 => Self::BFloat16,
            crate::interface::FloatEncoding::Float8E4M3 => Self::Float8E4M3,
            crate::interface::FloatEncoding::Float8E5M2 => Self::Float8E5M2,
            crate::interface::FloatEncoding::Float6E2M3 => Self::Float6E2M3,
            crate::interface::FloatEncoding::Float6E3M2 => Self::Float6E3M2,
            crate::interface::FloatEncoding::Float4E2M1 => Self::Float4E2M1,
            crate::interface::FloatEncoding::Float8E8M0 => Self::Float8E8M0,
            crate::interface::FloatEncoding::MxInt8 => Self::MxInt8,
        }
    }

    pub const fn is_float(self) -> bool {
        matches!(
            self,
            Self::Float16
                | Self::Float32
                | Self::Float64
                | Self::BFloat16
                | Self::Float8E4M3
                | Self::Float8E5M2
                | Self::Float6E2M3
                | Self::Float6E3M2
                | Self::Float4E2M1
                | Self::Float8E8M0
                | Self::MxInt8
        )
    }

    pub const fn is_encoded_float(self) -> bool {
        matches!(
            self,
            Self::BFloat16
                | Self::Float8E4M3
                | Self::Float8E5M2
                | Self::Float6E2M3
                | Self::Float6E3M2
                | Self::Float4E2M1
                | Self::Float8E8M0
                | Self::MxInt8
        )
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int16 => "int16",
            Self::Uint16 => "uint16",
            Self::Int32 => "int32",
            Self::Uint32 => "uint32",
            Self::Int64 => "int64",
            Self::Uint64 => "uint64",
            Self::Float16 => "float16",
            Self::Float32 => "float32",
            Self::Float64 => "float64",
            Self::BFloat16 => "bfloat16",
            Self::Float8E4M3 => "float8_e4m3",
            Self::Float8E5M2 => "float8_e5m2",
            Self::Float6E2M3 => "float6_e2m3",
            Self::Float6E3M2 => "float6_e3m2",
            Self::Float4E2M1 => "float4_e2m1",
            Self::Float8E8M0 => "float8_e8m0",
            Self::MxInt8 => "mxint8",
        }
    }

    pub const fn words(self) -> u32 {
        match self {
            Self::Bool
            | Self::Int16
            | Self::Uint16
            | Self::Int32
            | Self::Uint32
            | Self::Float16
            | Self::Float32
            | Self::BFloat16
            | Self::Float8E4M3
            | Self::Float8E5M2
            | Self::Float6E2M3
            | Self::Float6E3M2
            | Self::Float4E2M1
            | Self::Float8E8M0
            | Self::MxInt8 => 1,
            Self::Int64 | Self::Uint64 | Self::Float64 => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TraceMemory {
    #[default]
    Register,
    Output,
    Workgroup,
}

impl TraceMemory {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::Output => "output",
            Self::Workgroup => "workgroup",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TraceScope {
    Invocation(Invocation),
    Workgroup { workgroup: [u32; 3] },
}

impl TraceScope {
    pub const fn stage(self) -> TraceStage {
        match self {
            Self::Invocation(invocation) => invocation.stage(),
            Self::Workgroup { .. } => TraceStage::Compute,
        }
    }

    pub const fn invocation(self) -> Option<Invocation> {
        match self {
            Self::Invocation(invocation) => Some(invocation),
            Self::Workgroup { .. } => None,
        }
    }

    pub const fn workgroup(self) -> Option<[u32; 3]> {
        match self {
            Self::Invocation(_) => None,
            Self::Workgroup { workgroup } => Some(workgroup),
        }
    }
}

impl From<Invocation> for TraceScope {
    fn from(invocation: Invocation) -> Self {
        Self::Invocation(invocation)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TraceAccess {
    #[default]
    Value,
    Read,
    Write,
    Atomic,
}

impl TraceAccess {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Value => "value",
            Self::Read => "read",
            Self::Write => "write",
            Self::Atomic => "atomic",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TraceRole {
    #[default]
    Value,
    SubgroupLane,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubgroupOp {
    Add,
    Mul,
    Min,
    Max,
    BitAnd,
    BitOr,
    BitXor,
    LogicalAnd,
    LogicalOr,
    LogicalXor,
    Broadcast,
    Shuffle,
    All,
    Any,
    Ballot,
    Other,
}

impl SubgroupOp {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Mul => "mul",
            Self::Min => "min",
            Self::Max => "max",
            Self::BitAnd => "bitand",
            Self::BitOr => "bitor",
            Self::BitXor => "bitxor",
            Self::LogicalAnd => "logicaland",
            Self::LogicalOr => "logicalor",
            Self::LogicalXor => "logicalxor",
            Self::Broadcast => "broadcast",
            Self::Shuffle => "shuffle",
            Self::All => "all",
            Self::Any => "any",
            Self::Ballot => "ballot",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubgroupOperation {
    pub op: SubgroupOp,
    pub source: Option<u32>,
    pub lane: Option<u32>,
    pub lane_source: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TracePoint {
    pub result_id: u32,
    pub instruction: String,
    pub kind: ScalarKind,
    pub components: u32,
    pub memory: TraceMemory,
    pub access: TraceAccess,
    pub role: TraceRole,
    pub subgroup: Option<SubgroupOperation>,
    pub source: Option<crate::debug::SourceLocation>,
}

impl TracePoint {
    pub const fn words(&self) -> u32 {
        self.kind.words() * self.components
    }
}

#[derive(Clone, Debug)]
pub struct TraceConfig {
    pub scope: TraceScope,
    pub capacity: u32,
    pub spec_id: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Instrumented {
    pub spirv: Vec<u32>,
    pub points: Vec<TracePoint>,
    pub spec_id: u32,
    pub capacity: u32,
}

#[derive(Clone)]
pub struct Trace {
    pub pipeline: ObjectId,
    pub shader: ObjectId,
    pub shader_object: bool,
    pub stage: TraceStage,
    pub group: Option<u32>,
    pub scope: TraceScope,
    pub points: Vec<TracePoint>,
    pub records: Vec<TraceRecord>,
    pub capacity: u32,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScalarValue {
    Bool(bool),
    Int16(i16),
    Uint16(u16),
    Int32(i32),
    Uint32(u32),
    Int64(i64),
    Uint64(u64),
    Float16(f32),
    Float32(f32),
    Float64(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarrierKind {
    Control,
    Memory,
    Arrive,
    Wait,
}

impl BarrierKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Memory => "memory",
            Self::Arrive => "arrive",
            Self::Wait => "wait",
        }
    }

    pub const fn wire(self) -> u32 {
        match self {
            Self::Control => 0,
            Self::Memory => 1,
            Self::Arrive => 2,
            Self::Wait => 3,
        }
    }

    pub const fn from_wire(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Control),
            1 => Some(Self::Memory),
            2 => Some(Self::Arrive),
            3 => Some(Self::Wait),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BarrierSignature {
    pub execution_scope: Option<u32>,
    pub memory_scope: Option<u32>,
    pub semantics: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TraceEvent {
    Point {
        point: u32,
        values: Vec<ScalarValue>,
    },
    Barrier {
        kind: BarrierKind,
        signature: BarrierSignature,
    },
}

impl TraceEvent {
    pub const fn point(&self) -> Option<u32> {
        match self {
            Self::Point { point, .. } => Some(*point),
            Self::Barrier { .. } => None,
        }
    }

    pub fn values(&self) -> &[ScalarValue] {
        match self {
            Self::Point { values, .. } => values,
            Self::Barrier { .. } => &[],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraceRecord {
    pub invocation: Option<u32>,
    pub event: TraceEvent,
}

impl TraceRecord {
    pub const fn point(invocation: Option<u32>, point: u32, values: Vec<ScalarValue>) -> Self {
        Self {
            invocation,
            event: TraceEvent::Point { point, values },
        }
    }

    pub const fn barrier(invocation: Option<u32>, kind: BarrierKind) -> Self {
        Self {
            invocation,
            event: TraceEvent::Barrier {
                kind,
                signature: BarrierSignature {
                    execution_scope: None,
                    memory_scope: None,
                    semantics: 0,
                },
            },
        }
    }

    pub const fn barrier_with(
        invocation: Option<u32>,
        kind: BarrierKind,
        signature: BarrierSignature,
    ) -> Self {
        Self {
            invocation,
            event: TraceEvent::Barrier { kind, signature },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimulationPhase {
    pub index: u32,
    pub invocations: Vec<u32>,
    pub records: Vec<usize>,
    pub barriers: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubgroupSimulation {
    pub id: u32,
    pub invocations: Vec<u32>,
    pub lanes: Vec<(u32, u32)>,
    pub operations: usize,
    pub verified: usize,
    pub consistent: bool,
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Simulation {
    pub invocations: Vec<u32>,
    pub phases: Vec<SimulationPhase>,
    pub consistent: bool,
    pub diagnostics: Vec<String>,
    pub subgroups: Vec<SubgroupSimulation>,
}

#[derive(Clone, Debug)]
struct SimulationRecord {
    invocation: u32,
    event: TraceEvent,
}

impl Trace {
    pub fn simulate(&self) -> Option<Simulation> {
        self.scope.workgroup()?;
        let mut invocations: Vec<u32> = self
            .records
            .iter()
            .filter_map(|record| record.invocation)
            .collect();
        invocations.sort_unstable();
        invocations.dedup();
        let mut segments: BTreeMap<u32, Vec<Vec<usize>>> = BTreeMap::new();
        let mut barriers: BTreeMap<u32, Vec<Option<usize>>> = BTreeMap::new();
        let mut sequences: BTreeMap<u32, Vec<(BarrierKind, BarrierSignature)>> = BTreeMap::new();
        for &invocation in &invocations {
            segments.insert(invocation, vec![Vec::new()]);
            barriers.insert(invocation, vec![None]);
            sequences.insert(invocation, Vec::new());
        }
        for (index, record) in self.records.iter().enumerate() {
            let Some(invocation) = record.invocation else {
                continue;
            };
            let Some(invocation_segments) = segments.get_mut(&invocation) else {
                continue;
            };
            let Some(invocation_barriers) = barriers.get_mut(&invocation) else {
                continue;
            };
            if let TraceEvent::Barrier { kind, signature } = record.event {
                let phase = invocation_segments.len() - 1;
                invocation_barriers[phase] = Some(index);
                invocation_segments.push(Vec::new());
                invocation_barriers.push(None);
                if let Some(sequence) = sequences.get_mut(&invocation) {
                    sequence.push((kind, signature));
                }
            } else {
                invocation_segments
                    .last_mut()
                    .expect("simulation always holds a phase")
                    .push(index);
            }
        }
        let mut diagnostics = Vec::new();
        let mut consistent = true;
        let baseline = invocations
            .first()
            .and_then(|invocation| sequences.get(invocation))
            .cloned()
            .unwrap_or_default();
        for &invocation in invocations.iter().skip(1) {
            let Some(sequence) = sequences.get(&invocation) else {
                continue;
            };
            if sequence.len() != baseline.len() {
                consistent = false;
                diagnostics.push(format!(
                    "invocation {invocation} recorded {} barrier(s) while invocation {} recorded {}",
                    sequence.len(),
                    invocations[0],
                    baseline.len()
                ));
                continue;
            }
            for (index, (actual, expected)) in sequence.iter().zip(baseline.iter()).enumerate() {
                if actual != expected {
                    consistent = false;
                    diagnostics.push(format!(
                        "invocation {invocation} barrier {index} is {} {} but invocation {} uses {} {}",
                        actual.0.name(),
                        barrier_signature_name(actual.1),
                        invocations[0],
                        expected.0.name(),
                        barrier_signature_name(expected.1)
                    ));
                }
            }
        }
        let max_barriers = sequences.values().map(Vec::len).max().unwrap_or(0);
        let trailing = segments.values().any(|list| {
            list.last().is_some_and(|last| !last.is_empty()) && list.len() > max_barriers
        });
        let phase_count = max_barriers + usize::from(trailing);
        let mut phases = Vec::with_capacity(phase_count);
        for phase in 0..phase_count {
            let mut records = Vec::new();
            let mut active = Vec::new();
            for (&invocation, list) in &segments {
                if let Some(entries) = list.get(phase)
                    && !entries.is_empty()
                {
                    active.push(invocation);
                    records.extend(entries.iter().copied());
                }
            }
            let barriers = barriers
                .iter()
                .filter_map(|(&invocation, list)| {
                    list.get(phase)
                        .and_then(|entry| entry.is_some().then_some(invocation))
                })
                .collect();
            phases.push(SimulationPhase {
                index: phase as u32,
                invocations: active,
                records,
                barriers,
            });
        }
        let subgroups = self.simulate_subgroups(&invocations);
        for subgroup in &subgroups {
            if !subgroup.consistent {
                consistent = false;
                diagnostics.extend(subgroup.diagnostics.iter().cloned());
            }
        }
        Some(Simulation {
            invocations,
            phases,
            consistent,
            diagnostics,
            subgroups,
        })
    }

    fn simulate_subgroups(&self, invocations: &[u32]) -> Vec<SubgroupSimulation> {
        let Some(lane_point) = self
            .points
            .iter()
            .position(|point| point.role == TraceRole::SubgroupLane)
        else {
            return Vec::new();
        };
        let lane_point = lane_point as u32;
        let mut lanes: BTreeMap<u32, u32> = BTreeMap::new();
        for record in &self.records {
            let Some(invocation) = record.invocation else {
                continue;
            };
            if let TraceEvent::Point { point, values } = &record.event
                && *point == lane_point
                && let Some(lane) = values.first().and_then(scalar_u32)
            {
                lanes.insert(invocation, lane);
            }
        }
        if lanes.is_empty() {
            return Vec::new();
        }
        let mut groups: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
        for &invocation in invocations {
            let Some(&lane) = lanes.get(&invocation) else {
                continue;
            };
            let key = invocation.saturating_sub(lane);
            groups.entry(key).or_default().push((invocation, lane));
        }
        let records: Vec<SimulationRecord> = self
            .records
            .iter()
            .filter_map(|record| {
                Some(SimulationRecord {
                    invocation: record.invocation?,
                    event: record.event.clone(),
                })
            })
            .collect();
        let mut result = Vec::new();
        for (id, mut members) in groups {
            members.sort_by_key(|(_, lane)| *lane);
            let group_invocations: Vec<u32> = members.iter().map(|(inv, _)| *inv).collect();
            let mut diagnostics = Vec::new();
            let mut operations = 0usize;
            let mut verified = 0usize;
            for (point_index, point) in self.points.iter().enumerate() {
                let Some(operation) = point.subgroup else {
                    continue;
                };
                operations += 1;
                if point.components != 1 {
                    continue;
                }
                let point_index = point_index as u32;
                let mut values: BTreeMap<u32, Vec<ScalarValue>> = BTreeMap::new();
                for record in &records {
                    if !group_invocations.contains(&record.invocation) {
                        continue;
                    }
                    if let TraceEvent::Point {
                        point,
                        values: recorded,
                    } = &record.event
                        && *point == point_index
                        && let Some(value) = recorded.first().copied()
                    {
                        values.entry(record.invocation).or_default().push(value);
                    }
                }
                if values.len() != group_invocations.len() {
                    diagnostics.push(format!(
                        "subgroup {id} point {point_index} ({}): recorded by {} of {} lanes",
                        operation.op.name(),
                        values.len(),
                        group_invocations.len()
                    ));
                    continue;
                }
                let count = values.values().next().map_or(0, Vec::len);
                if values.values().any(|entries| entries.len() != count) {
                    diagnostics.push(format!(
                        "subgroup {id} point {point_index} ({}) executed a different number of times across lanes",
                        operation.op.name()
                    ));
                    continue;
                }
                if count == 0 {
                    continue;
                }
                let mut source_values: Option<BTreeMap<u32, Vec<ScalarValue>>> = None;
                if let Some(source) = operation.source {
                    source_values = point_values(&records, &group_invocations, source, count);
                }
                let lane_values: Option<BTreeMap<u32, Vec<ScalarValue>>> =
                    if matches!(operation.op, SubgroupOp::Broadcast | SubgroupOp::Shuffle) {
                        operation.lane_source.and_then(|source| {
                            point_values(&records, &group_invocations, source, count)
                        })
                    } else {
                        None
                    };
                let mut verified_operations = 0usize;
                for occurrence in 0..count {
                    let actual: Vec<ScalarValue> = members
                        .iter()
                        .map(|(invocation, _)| values[invocation][occurrence])
                        .collect();
                    let (expected, dataflow) = match &source_values {
                        Some(source) => {
                            let inputs: Vec<ScalarValue> = members
                                .iter()
                                .map(|(invocation, _)| source[invocation][occurrence])
                                .collect();
                            if matches!(operation.op, SubgroupOp::Broadcast | SubgroupOp::Shuffle) {
                                let lanes: Option<Vec<u32>> = if let Some(lanes) = &lane_values {
                                    members
                                        .iter()
                                        .map(|(invocation, _)| {
                                            scalar_u32(&lanes[invocation][occurrence])
                                        })
                                        .collect()
                                } else {
                                    operation.lane.map(|lane| vec![lane; members.len()])
                                };
                                let Some(lanes) = lanes else {
                                    continue;
                                };
                                let mut expected = Vec::with_capacity(members.len());
                                let mut complete = true;
                                for lane in lanes {
                                    let Some(position) = members
                                        .iter()
                                        .position(|(_, member_lane)| *member_lane == lane)
                                    else {
                                        complete = false;
                                        break;
                                    };
                                    expected.push(inputs[position]);
                                }
                                if complete {
                                    (Some(expected), true)
                                } else {
                                    (None, true)
                                }
                            } else {
                                (
                                    subgroup_expected(operation, &inputs)
                                        .map(|value| vec![value; members.len()]),
                                    true,
                                )
                            }
                        }
                        None => {
                            if matches!(
                                operation.op,
                                SubgroupOp::Broadcast | SubgroupOp::Shuffle | SubgroupOp::Other
                            ) {
                                (None, false)
                            } else {
                                (Some(vec![actual[0]; members.len()]), false)
                            }
                        }
                    };
                    let Some(expected) = expected else {
                        continue;
                    };
                    let mut matched = expected.len() == actual.len();
                    for (((invocation, _), value), expected) in
                        members.iter().zip(actual.iter()).zip(expected.iter())
                    {
                        if !scalar_equal(*value, *expected) {
                            matched = false;
                            diagnostics.push(format!(
                                "subgroup {id} point {point_index} ({}) occurrence {occurrence} invocation {invocation} recorded {} but data flow yields {}",
                                operation.op.name(),
                                scalar_text(*value),
                                scalar_text(*expected)
                            ));
                        }
                    }
                    if dataflow && matched {
                        verified_operations += 1;
                    }
                }
                if verified_operations != 0 {
                    verified += 1;
                }
            }
            let consistent = diagnostics.is_empty();
            result.push(SubgroupSimulation {
                id,
                invocations: group_invocations,
                lanes: members,
                operations,
                verified,
                consistent,
                diagnostics,
            });
        }
        result
    }
}

fn barrier_signature_name(signature: BarrierSignature) -> String {
    format!(
        "execution={:?} memory={:?} semantics={:#x}",
        signature.execution_scope, signature.memory_scope, signature.semantics
    )
}

fn scalar_u32(value: &ScalarValue) -> Option<u32> {
    Some(match value {
        ScalarValue::Bool(value) => u32::from(*value),
        ScalarValue::Int16(value) => u32::try_from(*value).ok()?,
        ScalarValue::Uint16(value) => u32::from(*value),
        ScalarValue::Int32(value) => u32::try_from(*value).ok()?,
        ScalarValue::Uint32(value) => *value,
        ScalarValue::Int64(value) => u32::try_from(*value).ok()?,
        ScalarValue::Uint64(value) => u32::try_from(*value).ok()?,
        ScalarValue::Float16(value) | ScalarValue::Float32(value) => {
            if *value >= 0.0 {
                *value as u32
            } else {
                return None;
            }
        }
        ScalarValue::Float64(value) => {
            if *value >= 0.0 {
                *value as u32
            } else {
                return None;
            }
        }
    })
}

fn scalar_text(value: ScalarValue) -> String {
    match value {
        ScalarValue::Bool(value) => value.to_string(),
        ScalarValue::Int16(value) => value.to_string(),
        ScalarValue::Uint16(value) => value.to_string(),
        ScalarValue::Int32(value) => value.to_string(),
        ScalarValue::Uint32(value) => value.to_string(),
        ScalarValue::Int64(value) => value.to_string(),
        ScalarValue::Uint64(value) => value.to_string(),
        ScalarValue::Float16(value) | ScalarValue::Float32(value) => value.to_string(),
        ScalarValue::Float64(value) => value.to_string(),
    }
}

fn scalar_equal(left: ScalarValue, right: ScalarValue) -> bool {
    match (left, right) {
        (
            ScalarValue::Float16(a) | ScalarValue::Float32(a),
            ScalarValue::Float16(b) | ScalarValue::Float32(b),
        ) => (a - b).abs() <= 1e-5,
        (ScalarValue::Float64(a), ScalarValue::Float64(b)) => (a - b).abs() <= 1e-9,
        (ScalarValue::Float32(a), ScalarValue::Float64(b))
        | (ScalarValue::Float16(a), ScalarValue::Float64(b)) => (f64::from(a) - b).abs() <= 1e-9,
        (ScalarValue::Float64(a), ScalarValue::Float32(b))
        | (ScalarValue::Float64(a), ScalarValue::Float16(b)) => (a - f64::from(b)).abs() <= 1e-9,
        _ => left == right,
    }
}

fn scalar_truthy(value: ScalarValue) -> bool {
    match value {
        ScalarValue::Bool(value) => value,
        ScalarValue::Int16(value) => value != 0,
        ScalarValue::Uint16(value) => value != 0,
        ScalarValue::Int32(value) => value != 0,
        ScalarValue::Uint32(value) => value != 0,
        ScalarValue::Int64(value) => value != 0,
        ScalarValue::Uint64(value) => value != 0,
        ScalarValue::Float16(value) | ScalarValue::Float32(value) => value != 0.0,
        ScalarValue::Float64(value) => value != 0.0,
    }
}

fn scalar_float(value: ScalarValue) -> Option<f64> {
    Some(match value {
        ScalarValue::Float16(value) | ScalarValue::Float32(value) => f64::from(value),
        ScalarValue::Float64(value) => value,
        _ => return None,
    })
}

fn scalar_bits(value: ScalarValue) -> Option<u128> {
    Some(match value {
        ScalarValue::Bool(value) => u128::from(value),
        ScalarValue::Int16(value) => u128::from(value as i64 as u16),
        ScalarValue::Uint16(value) => u128::from(value),
        ScalarValue::Int32(value) => u128::from(value as i64 as u32),
        ScalarValue::Uint32(value) => u128::from(value),
        ScalarValue::Int64(value) => u128::from(value as u64),
        ScalarValue::Uint64(value) => u128::from(value),
        ScalarValue::Float16(_) | ScalarValue::Float32(_) | ScalarValue::Float64(_) => {
            return None;
        }
    })
}

fn scalar_from_float(kind: ScalarKind, value: f64) -> ScalarValue {
    match kind {
        ScalarKind::Float64 => ScalarValue::Float64(value),
        _ => ScalarValue::Float32(value as f32),
    }
}

fn scalar_from_bits(kind: ScalarKind, bits: u128) -> ScalarValue {
    match kind {
        ScalarKind::Bool => ScalarValue::Bool(bits != 0),
        ScalarKind::Int16 => ScalarValue::Int16(bits as u16 as i16),
        ScalarKind::Uint16 => ScalarValue::Uint16(bits as u16),
        ScalarKind::Int32 => ScalarValue::Int32(bits as u32 as i32),
        ScalarKind::Uint32 => ScalarValue::Uint32(bits as u32),
        ScalarKind::Int64 => ScalarValue::Int64(bits as u64 as i64),
        ScalarKind::Uint64 => ScalarValue::Uint64(bits as u64),
        ScalarKind::BFloat16
        | ScalarKind::Float8E4M3
        | ScalarKind::Float8E5M2
        | ScalarKind::Float6E2M3
        | ScalarKind::Float6E3M2
        | ScalarKind::Float4E2M1
        | ScalarKind::Float8E8M0
        | ScalarKind::MxInt8
        | ScalarKind::Float16
        | ScalarKind::Float32 => ScalarValue::Float32(f32::from_bits(bits as u32)),
        ScalarKind::Float64 => ScalarValue::Float64(f64::from_bits(bits as u64)),
    }
}

fn point_values(
    records: &[SimulationRecord],
    invocations: &[u32],
    point_index: u32,
    count: usize,
) -> Option<BTreeMap<u32, Vec<ScalarValue>>> {
    let mut map: BTreeMap<u32, Vec<ScalarValue>> = BTreeMap::new();
    for record in records {
        if !invocations.contains(&record.invocation) {
            continue;
        }
        if let TraceEvent::Point {
            point,
            values: recorded,
        } = &record.event
            && *point == point_index
            && recorded.len() == 1
            && let Some(value) = recorded.first().copied()
        {
            map.entry(record.invocation).or_default().push(value);
        }
    }
    if map.len() == invocations.len() && map.values().all(|entries| entries.len() == count) {
        Some(map)
    } else {
        None
    }
}

fn subgroup_expected(operation: SubgroupOperation, inputs: &[ScalarValue]) -> Option<ScalarValue> {
    let first = *inputs.first()?;
    let float = scalar_float(first).is_some();
    match operation.op {
        SubgroupOp::Add | SubgroupOp::Mul | SubgroupOp::Min | SubgroupOp::Max => {
            if float {
                let values = inputs
                    .iter()
                    .map(|value| scalar_float(*value))
                    .collect::<Option<Vec<f64>>>()?;
                let value = match operation.op {
                    SubgroupOp::Add => values.iter().copied().sum::<f64>(),
                    SubgroupOp::Mul => values.iter().copied().product::<f64>(),
                    SubgroupOp::Min => values.iter().copied().fold(f64::INFINITY, f64::min),
                    SubgroupOp::Max => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    _ => unreachable!(),
                };
                return Some(scalar_from_float(first_kind(first), value));
            }
            let signed = matches!(
                first,
                ScalarValue::Int16(_) | ScalarValue::Int32(_) | ScalarValue::Int64(_)
            );
            if signed {
                let values = inputs
                    .iter()
                    .map(|value| match value {
                        ScalarValue::Int16(v) => Some(i128::from(*v)),
                        ScalarValue::Int32(v) => Some(i128::from(*v)),
                        ScalarValue::Int64(v) => Some(i128::from(*v)),
                        _ => None,
                    })
                    .collect::<Option<Vec<i128>>>()?;
                let value = match operation.op {
                    SubgroupOp::Add => values.iter().sum::<i128>(),
                    SubgroupOp::Mul => values.iter().product::<i128>(),
                    SubgroupOp::Min => values.iter().copied().min()?,
                    SubgroupOp::Max => values.iter().copied().max()?,
                    _ => unreachable!(),
                };
                Some(scalar_from_bits(first_kind(first), value as u128))
            } else {
                let values = inputs
                    .iter()
                    .map(|value| scalar_bits(*value))
                    .collect::<Option<Vec<u128>>>()?;
                let value = match operation.op {
                    SubgroupOp::Add => values.iter().sum::<u128>(),
                    SubgroupOp::Mul => values.iter().product::<u128>(),
                    SubgroupOp::Min => values.iter().copied().min()?,
                    SubgroupOp::Max => values.iter().copied().max()?,
                    _ => unreachable!(),
                };
                Some(scalar_from_bits(first_kind(first), value))
            }
        }
        SubgroupOp::BitAnd | SubgroupOp::BitOr | SubgroupOp::BitXor => {
            let values = inputs
                .iter()
                .map(|value| scalar_bits(*value))
                .collect::<Option<Vec<u128>>>()?;
            let value = match operation.op {
                SubgroupOp::BitAnd => values.iter().copied().fold(!0u128, |a, b| a & b),
                SubgroupOp::BitOr => values.iter().copied().fold(0u128, |a, b| a | b),
                SubgroupOp::BitXor => values.iter().copied().fold(0u128, |a, b| a ^ b),
                _ => unreachable!(),
            };
            Some(scalar_from_bits(first_kind(first), value))
        }
        SubgroupOp::LogicalAnd | SubgroupOp::All => Some(ScalarValue::Bool(
            inputs.iter().all(|value| scalar_truthy(*value)),
        )),
        SubgroupOp::LogicalOr | SubgroupOp::Any => Some(ScalarValue::Bool(
            inputs.iter().any(|value| scalar_truthy(*value)),
        )),
        SubgroupOp::LogicalXor => Some(ScalarValue::Bool(
            inputs.iter().filter(|value| scalar_truthy(**value)).count() % 2 == 1,
        )),
        SubgroupOp::Ballot => None,
        SubgroupOp::Broadcast | SubgroupOp::Shuffle | SubgroupOp::Other => None,
    }
}

fn first_kind(value: ScalarValue) -> ScalarKind {
    match value {
        ScalarValue::Bool(_) => ScalarKind::Bool,
        ScalarValue::Int16(_) => ScalarKind::Int16,
        ScalarValue::Uint16(_) => ScalarKind::Uint16,
        ScalarValue::Int32(_) => ScalarKind::Int32,
        ScalarValue::Uint32(_) => ScalarKind::Uint32,
        ScalarValue::Int64(_) => ScalarKind::Int64,
        ScalarValue::Uint64(_) => ScalarKind::Uint64,
        ScalarValue::Float16(_) => ScalarKind::Float16,
        ScalarValue::Float32(_) => ScalarKind::Float32,
        ScalarValue::Float64(_) => ScalarKind::Float64,
    }
}

#[derive(Clone, Copy)]
struct ScalarInfo {
    kind: ScalarKind,
    components: u32,
    component_type: Word,
}

impl ScalarInfo {
    const fn words(self) -> u32 {
        self.kind.words() * self.components
    }
}

fn scalar_info(types: &TypeIndex, type_id: Word) -> Option<ScalarInfo> {
    let (kind, component_type) = match types.node(type_id)? {
        TypeNode::Bool => (ScalarKind::Bool, type_id),
        TypeNode::Int {
            width: 16,
            signed: true,
        } => (ScalarKind::Int16, type_id),
        TypeNode::Int {
            width: 16,
            signed: false,
        } => (ScalarKind::Uint16, type_id),
        TypeNode::Int {
            width: 32,
            signed: true,
        } => (ScalarKind::Int32, type_id),
        TypeNode::Int {
            width: 32,
            signed: false,
        } => (ScalarKind::Uint32, type_id),
        TypeNode::Float {
            width,
            encoding: crate::interface::FloatEncoding::Ieee,
        } if *width == 16 => (ScalarKind::Float16, type_id),
        TypeNode::Float {
            width,
            encoding: crate::interface::FloatEncoding::Ieee,
        } if *width == 32 => (ScalarKind::Float32, type_id),
        TypeNode::Float {
            width,
            encoding: crate::interface::FloatEncoding::Ieee,
        } if *width == 64 => (ScalarKind::Float64, type_id),
        TypeNode::Float { width, encoding }
            if *encoding != crate::interface::FloatEncoding::Ieee && encoding.bits() == *width =>
        {
            (ScalarKind::from_encoding(*encoding, *width), type_id)
        }
        TypeNode::Int {
            width: 64,
            signed: true,
        } => (ScalarKind::Int64, type_id),
        TypeNode::Int {
            width: 64,
            signed: false,
        } => (ScalarKind::Uint64, type_id),
        TypeNode::Vector { component, count }
        | TypeNode::CooperativeVector { component, count } => {
            let inner = scalar_info(types, *component)?;
            if inner.components != 1 {
                return None;
            }
            return Some(ScalarInfo {
                kind: inner.kind,
                components: *count,
                component_type: *component,
            });
        }
        _ => return None,
    };
    Some(ScalarInfo {
        kind,
        components: 1,
        component_type,
    })
}

pub fn instrument(words: &[u32], config: &TraceConfig) -> Result<Instrumented> {
    if config.capacity == 0 || config.capacity > MAX_CAPACITY {
        return Err(Error::TraceCapacity {
            capacity: config.capacity,
            max: MAX_CAPACITY,
        });
    }
    let mut edit = EditModule::parse(words)?;
    let types = edit.type_index();
    let decorations = DecorationIndex::collect(&edit.module);
    let entry = find_entry(&edit, config.scope.stage())?;
    let spec_id = resolve_instrument_spec_id(&edit, config.spec_id)?;
    prepare_physical_module(&mut edit);
    let base = emit_address_spec_constant(&mut edit, spec_id);
    let value_types = collect_value_types(&edit.module);
    let pointer_bases = collect_pointer_bases(&edit.module);
    let constants = collect_constants(&edit.module);
    let files = crate::debug::spirv_files(&edit.module);

    let workgroup = matches!(config.scope, TraceScope::Workgroup { .. });
    let mut points: Vec<TracePoint> = Vec::new();
    let mut pending = Vec::new();
    let mut barriers = Vec::new();
    let mut subgroup_sources: Vec<(usize, Word)> = Vec::new();
    let mut subgroup_lanes: Vec<(usize, Word)> = Vec::new();
    for (function_index, function) in edit.module.functions.iter().enumerate() {
        let mut current = None;
        for (block_index, block) in function.blocks.iter().enumerate() {
            let last_phi = block
                .instructions
                .iter()
                .rposition(|instruction| instruction.class.opcode == Op::Phi);
            for (instruction_index, instruction) in block.instructions.iter().enumerate() {
                crate::debug::update_spirv_location(instruction, &files, &mut current);
                if instruction.class.opcode == Op::Store {
                    if let Some((pointer, value)) = store_operands(instruction)
                        && let Some(memory) = pointer_memory(&types, &pointer_bases, pointer)
                            .filter(|memory| workgroup || *memory != TraceMemory::Workgroup)
                        && let Some(value_type) = value_types.get(&value)
                        && let Some(info) = scalar_info(&types, *value_type)
                        && info.words() <= MAX_PAYLOAD_WORDS
                    {
                        let point = points.len() as u32;
                        points.push(TracePoint {
                            result_id: value,
                            instruction: edit
                                .raw_text(instruction)
                                .unwrap_or_else(|| instruction.disassemble()),
                            kind: info.kind,
                            components: info.components,
                            memory,
                            access: TraceAccess::Write,
                            role: TraceRole::Value,
                            subgroup: None,
                            source: current.clone(),
                        });
                        pending.push((
                            (function_index, block_index, instruction_index),
                            info,
                            value,
                            point,
                        ));
                    }
                    continue;
                }
                if instruction.class.opcode == Op::AtomicStore {
                    if let Some((pointer, value)) = atomic_store_operands(instruction)
                        && let Some(memory) = pointer_memory(&types, &pointer_bases, pointer)
                        && memory == TraceMemory::Workgroup
                        && let Some(value_type) = value_types.get(&value)
                        && let Some(info) = scalar_info(&types, *value_type)
                        && info.words() <= MAX_PAYLOAD_WORDS
                    {
                        let point = points.len() as u32;
                        points.push(TracePoint {
                            result_id: value,
                            instruction: edit
                                .raw_text(instruction)
                                .unwrap_or_else(|| instruction.disassemble()),
                            kind: info.kind,
                            components: info.components,
                            memory,
                            access: TraceAccess::Atomic,
                            role: TraceRole::Value,
                            subgroup: None,
                            source: current.clone(),
                        });
                        pending.push((
                            (function_index, block_index, instruction_index),
                            info,
                            value,
                            point,
                        ));
                    }
                    continue;
                }
                let marker = match instruction.class.opcode {
                    Op::ControlBarrier => Some(BarrierKind::Control),
                    Op::MemoryBarrier => Some(BarrierKind::Memory),
                    Op::ControlBarrierArriveINTEL => Some(BarrierKind::Arrive),
                    Op::ControlBarrierWaitINTEL => Some(BarrierKind::Wait),
                    _ => None,
                };
                if let Some(kind) = marker {
                    if workgroup {
                        let signature = barrier_signature(instruction, kind, &constants);
                        barriers.push((
                            (function_index, block_index, instruction_index),
                            kind,
                            signature,
                        ));
                    }
                    continue;
                }
                let (Some(result_type), Some(result_id)) =
                    (instruction.result_type, instruction.result_id)
                else {
                    continue;
                };
                let Some(info) = scalar_info(&types, result_type) else {
                    continue;
                };
                if info.words() > MAX_PAYLOAD_WORDS {
                    continue;
                }
                let opcode = instruction.class.opcode;
                let atomic = is_atomic_opcode(opcode);
                let pointer = instruction.operands.first().and_then(operand_word);
                let pointer_mem =
                    pointer.and_then(|pointer| pointer_memory(&types, &pointer_bases, pointer));
                let (memory, access) = if atomic {
                    let memory = if workgroup || pointer_mem != Some(TraceMemory::Workgroup) {
                        pointer_mem.unwrap_or(TraceMemory::Register)
                    } else {
                        TraceMemory::Register
                    };
                    (memory, TraceAccess::Atomic)
                } else if workgroup
                    && opcode == Op::Load
                    && pointer_mem == Some(TraceMemory::Workgroup)
                {
                    (TraceMemory::Workgroup, TraceAccess::Read)
                } else {
                    (TraceMemory::Register, TraceAccess::Value)
                };
                let role = if opcode == Op::Load
                    && pointer
                        .and_then(|pointer| pointer_variable(&types, &pointer_bases, pointer))
                        .and_then(|variable| decorations.built_in(variable))
                        == Some(BuiltIn::SubgroupLocalInvocationId)
                {
                    TraceRole::SubgroupLane
                } else {
                    TraceRole::Value
                };
                let subgroup = subgroup_metadata(opcode, instruction, &constants);
                let point = points.len() as u32;
                let source_id = subgroup.as_ref().and_then(|(_, source, _)| *source);
                let lane_id = subgroup.as_ref().and_then(|(_, _, lane)| *lane);
                points.push(TracePoint {
                    result_id,
                    instruction: edit
                        .raw_text(instruction)
                        .unwrap_or_else(|| instruction.disassemble()),
                    kind: info.kind,
                    components: info.components,
                    memory,
                    access,
                    role,
                    subgroup: subgroup.map(|(operation, _, _)| operation),
                    source: current.clone(),
                });
                if let Some(source_id) = source_id {
                    subgroup_sources.push((point as usize, source_id));
                }
                if let Some(lane_id) = lane_id {
                    subgroup_lanes.push((point as usize, lane_id));
                }
                let target = if opcode == Op::Phi {
                    (
                        function_index,
                        block_index,
                        last_phi.unwrap_or(instruction_index),
                    )
                } else {
                    (function_index, block_index, instruction_index)
                };
                pending.push((target, info, result_id, point));
            }
        }
    }
    for (point_index, source_id) in subgroup_sources {
        if let Some(source_index) = points.iter().position(|point| point.result_id == source_id)
            && let Some(operation) = points[point_index].subgroup.as_mut()
        {
            operation.source = Some(source_index as u32);
        }
    }
    for (point_index, lane_id) in subgroup_lanes {
        if let Some(lane_index) = points.iter().position(|point| point.result_id == lane_id)
            && let Some(operation) = points[point_index].subgroup.as_mut()
        {
            operation.lane_source = Some(lane_index as u32);
        }
    }

    let active = create_active_variable(&mut edit, entry);
    let invocation = matches!(config.scope, TraceScope::Workgroup { .. })
        .then(|| create_invocation_variable(&mut edit, entry));
    let guard = build_guard(
        &mut edit,
        &types,
        &decorations,
        entry,
        active,
        invocation,
        config.scope,
    )?;
    let mut emitter = TraceEmitter::new(
        &mut edit,
        base,
        config.capacity,
        entry,
        invocation,
        workgroup,
    );
    let mut emissions: HashMap<(usize, usize, usize), Vec<Instruction>> = HashMap::new();
    for (target, info, result_id, point) in pending {
        let mut instructions = Vec::new();
        emitter.emit(&mut instructions, info, result_id, point)?;
        emissions.entry(target).or_default().extend(instructions);
    }
    for (target, kind, signature) in barriers {
        let mut instructions = Vec::new();
        emitter.emit_marker(&mut instructions, kind, signature);
        emissions.entry(target).or_default().extend(instructions);
    }
    gate_recordings(&mut edit, active, emissions);
    install_guard(&mut edit, entry, &guard)?;

    Ok(Instrumented {
        spirv: edit.assemble(),
        points,
        spec_id,
        capacity: config.capacity,
    })
}

fn collect_value_types(module: &rspirv::dr::Module) -> HashMap<Word, Word> {
    let mut types = HashMap::new();
    for instruction in &module.types_global_values {
        if let (Some(result_type), Some(result_id)) =
            (instruction.result_type, instruction.result_id)
        {
            types.insert(result_id, result_type);
        }
    }
    for function in &module.functions {
        for parameter in &function.parameters {
            if let (Some(result_type), Some(result_id)) =
                (parameter.result_type, parameter.result_id)
            {
                types.insert(result_id, result_type);
            }
        }
        for block in &function.blocks {
            for instruction in &block.instructions {
                if let (Some(result_type), Some(result_id)) =
                    (instruction.result_type, instruction.result_id)
                {
                    types.insert(result_id, result_type);
                }
            }
        }
    }
    types
}

fn collect_pointer_bases(module: &rspirv::dr::Module) -> HashMap<Word, Word> {
    let mut bases = HashMap::new();
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                let Some(result_id) = instruction.result_id else {
                    continue;
                };
                let is_pointer_op = matches!(
                    instruction.class.opcode,
                    Op::AccessChain
                        | Op::InBoundsAccessChain
                        | Op::CopyObject
                        | Op::RawAccessChainNV
                        | Op::UntypedAccessChainKHR
                        | Op::UntypedInBoundsAccessChainKHR
                        | Op::UntypedPtrAccessChainKHR
                        | Op::UntypedInBoundsPtrAccessChainKHR
                );
                if !is_pointer_op {
                    continue;
                }
                let base_index = usize::from(matches!(
                    instruction.class.opcode,
                    Op::UntypedAccessChainKHR
                        | Op::UntypedInBoundsAccessChainKHR
                        | Op::UntypedPtrAccessChainKHR
                        | Op::UntypedInBoundsPtrAccessChainKHR
                ));
                if let Some(Operand::IdRef(base)) = instruction.operands.get(base_index) {
                    bases.insert(result_id, *base);
                }
            }
        }
    }
    bases
}

fn collect_constants(module: &rspirv::dr::Module) -> HashMap<Word, u32> {
    let mut constants = HashMap::new();
    for instruction in &module.types_global_values {
        if !matches!(instruction.class.opcode, Op::Constant | Op::SpecConstant) {
            continue;
        }
        let (Some(result_id), Some(value)) = (
            instruction.result_id,
            instruction.operands.first().and_then(operand_word),
        ) else {
            continue;
        };
        constants.insert(result_id, value);
    }
    constants
}

fn operand_word(operand: &Operand) -> Option<u32> {
    match operand {
        Operand::IdRef(word)
        | Operand::IdScope(word)
        | Operand::IdMemorySemantics(word)
        | Operand::LiteralBit32(word) => Some(*word),
        _ => None,
    }
}

fn constant_word(constants: &HashMap<Word, u32>, operand: &Operand) -> Option<u32> {
    match operand {
        Operand::IdRef(id) | Operand::IdScope(id) | Operand::IdMemorySemantics(id) => {
            constants.get(id).copied()
        }
        Operand::LiteralBit32(value) => Some(*value),
        _ => None,
    }
}

fn barrier_signature(
    instruction: &Instruction,
    kind: BarrierKind,
    constants: &HashMap<Word, u32>,
) -> BarrierSignature {
    let words: Vec<Option<u32>> = instruction
        .operands
        .iter()
        .map(|operand| constant_word(constants, operand))
        .collect();
    match kind {
        BarrierKind::Control | BarrierKind::Arrive | BarrierKind::Wait => BarrierSignature {
            execution_scope: words.first().copied().flatten(),
            memory_scope: words.get(1).copied().flatten(),
            semantics: words.get(2).copied().flatten().unwrap_or(0),
        },
        BarrierKind::Memory => BarrierSignature {
            execution_scope: None,
            memory_scope: words.first().copied().flatten(),
            semantics: words.get(1).copied().flatten().unwrap_or(0),
        },
    }
}

fn atomic_store_operands(instruction: &Instruction) -> Option<(Word, Word)> {
    let [Operand::IdRef(pointer), .., Operand::IdRef(value)] = instruction.operands.as_slice()
    else {
        return None;
    };
    Some((*pointer, *value))
}

fn is_atomic_opcode(opcode: Op) -> bool {
    matches!(
        opcode,
        Op::AtomicLoad
            | Op::AtomicExchange
            | Op::AtomicCompareExchange
            | Op::AtomicCompareExchangeWeak
            | Op::AtomicIIncrement
            | Op::AtomicIDecrement
            | Op::AtomicIAdd
            | Op::AtomicISub
            | Op::AtomicSMin
            | Op::AtomicUMin
            | Op::AtomicSMax
            | Op::AtomicUMax
            | Op::AtomicAnd
            | Op::AtomicOr
            | Op::AtomicXor
            | Op::AtomicFAddEXT
            | Op::AtomicFMinEXT
            | Op::AtomicFMaxEXT
    )
}

fn subgroup_opcode(opcode: Op) -> Option<SubgroupOp> {
    Some(match opcode {
        Op::GroupNonUniformIAdd | Op::GroupNonUniformFAdd => SubgroupOp::Add,
        Op::GroupNonUniformIMul | Op::GroupNonUniformFMul => SubgroupOp::Mul,
        Op::GroupNonUniformSMin | Op::GroupNonUniformUMin | Op::GroupNonUniformFMin => {
            SubgroupOp::Min
        }
        Op::GroupNonUniformSMax | Op::GroupNonUniformUMax | Op::GroupNonUniformFMax => {
            SubgroupOp::Max
        }
        Op::GroupNonUniformBitwiseAnd => SubgroupOp::BitAnd,
        Op::GroupNonUniformBitwiseOr => SubgroupOp::BitOr,
        Op::GroupNonUniformBitwiseXor => SubgroupOp::BitXor,
        Op::GroupNonUniformLogicalAnd => SubgroupOp::LogicalAnd,
        Op::GroupNonUniformLogicalOr => SubgroupOp::LogicalOr,
        Op::GroupNonUniformLogicalXor => SubgroupOp::LogicalXor,
        Op::GroupNonUniformBroadcast | Op::GroupNonUniformBroadcastFirst => SubgroupOp::Broadcast,
        Op::GroupNonUniformShuffle => SubgroupOp::Shuffle,
        Op::GroupNonUniformAll => SubgroupOp::All,
        Op::GroupNonUniformAny => SubgroupOp::Any,
        Op::GroupNonUniformBallot => SubgroupOp::Ballot,
        _ => return None,
    })
}

fn id_operand(operand: &Operand) -> Option<Word> {
    match operand {
        Operand::IdRef(word) | Operand::IdScope(word) => Some(*word),
        _ => None,
    }
}

fn subgroup_metadata(
    opcode: Op,
    instruction: &Instruction,
    constants: &HashMap<Word, u32>,
) -> Option<(SubgroupOperation, Option<Word>, Option<Word>)> {
    let mut op = subgroup_opcode(opcode)?;
    let group_position = instruction
        .operands
        .iter()
        .position(|operand| matches!(operand, Operand::GroupOperation(_)));
    if let Some(position) = group_position
        && let Some(Operand::GroupOperation(operation)) = instruction.operands.get(position)
        && *operation != GroupOperation::Reduce
    {
        op = SubgroupOp::Other;
    }
    let value_index = group_position.map_or(1, |position| position + 1);
    let source = instruction.operands.get(value_index).and_then(id_operand);
    let mut lane = None;
    let mut lane_source = None;
    if opcode == Op::GroupNonUniformBroadcastFirst {
        lane = Some(0);
    } else if matches!(op, SubgroupOp::Broadcast | SubgroupOp::Shuffle) {
        let operand = instruction.operands.get(value_index + 1);
        if let Some(value) = operand.and_then(|operand| constant_word(constants, operand)) {
            lane = Some(value);
        } else {
            lane_source = operand.and_then(id_operand);
        }
    }
    Some((
        SubgroupOperation {
            op,
            source: None,
            lane,
            lane_source: None,
        },
        source,
        lane_source,
    ))
}

fn pointer_variable(types: &TypeIndex, bases: &HashMap<Word, Word>, pointer: Word) -> Option<Word> {
    let mut current = pointer;
    for _ in 0..32 {
        if types.variables.contains_key(&current) {
            return Some(current);
        }
        current = *bases.get(&current)?;
    }
    None
}

fn pointer_memory(
    types: &TypeIndex,
    bases: &HashMap<Word, Word>,
    pointer: Word,
) -> Option<TraceMemory> {
    let mut current = pointer;
    for _ in 0..32 {
        match types.variable_storage(current) {
            Some(StorageClass::Output) => return Some(TraceMemory::Output),
            Some(StorageClass::Workgroup) => return Some(TraceMemory::Workgroup),
            _ => {}
        }
        let base = bases.get(&current)?;
        current = *base;
    }
    None
}

fn store_operands(instruction: &Instruction) -> Option<(Word, Word)> {
    let [Operand::IdRef(pointer), Operand::IdRef(value), ..] = instruction.operands.as_slice()
    else {
        return None;
    };
    Some((*pointer, *value))
}

fn find_entry(edit: &EditModule, stage: TraceStage) -> Result<Word> {
    let models = stage.execution_models();
    edit.module
        .entry_points
        .iter()
        .find_map(|instruction| match instruction.operands.as_slice() {
            [
                Operand::ExecutionModel(entry_model),
                Operand::IdRef(function),
                ..,
            ] if models.contains(entry_model) => Some(*function),
            _ => None,
        })
        .ok_or(Error::NoStageEntry {
            stage: stage.name(),
        })
}

struct TraceEmitter<'a> {
    edit: &'a mut EditModule,
    base: Word,
    counter: Word,
    capacity: Word,
    uint: Word,
    ulong: Word,
    boolean: Word,
    one: Word,
    zero: Word,
    record_bytes: Word,
    pointer: Word,
    invocation: Option<Word>,
    atomic: Option<(Word, Word, Word)>,
}

impl<'a> TraceEmitter<'a> {
    fn new(
        edit: &'a mut EditModule,
        base: Word,
        capacity: u32,
        entry: Word,
        invocation: Option<Word>,
        workgroup: bool,
    ) -> Self {
        let uint = edit.type_int(32, false);
        let ulong = edit.type_int(64, false);
        let boolean = edit.type_bool();
        let zero = edit.constant_u32(0);
        let one = edit.constant_u32(1);
        let counter_capacity = edit.constant_u32(capacity);
        let record_bytes = edit.constant_u32(RECORD_BYTES);
        let counter = if workgroup {
            0
        } else {
            let private_pointer = edit.type_pointer(StorageClass::Private, uint);
            let counter = edit.fresh_id();
            edit.module.types_global_values.push(inst(
                Op::Variable,
                Some(private_pointer),
                Some(counter),
                vec![
                    Operand::StorageClass(StorageClass::Private),
                    Operand::IdRef(zero),
                ],
            ));
            if edit.version_at_least(1, 4) {
                edit.append_entry_point_interface(entry, counter);
            }
            counter
        };
        let atomic = workgroup.then(|| {
            let scope = edit.constant_u32(Scope::Device as u32);
            let semantics = edit.constant_u32(MemorySemantics::ACQUIRE_RELEASE.bits());
            let offset = edit.constant_u64(u64::from(capacity + 1) * u64::from(RECORD_BYTES));
            (scope, semantics, offset)
        });
        let pointer = edit.type_pointer(StorageClass::PhysicalStorageBuffer, uint);
        Self {
            edit,
            base,
            counter,
            capacity: counter_capacity,
            uint,
            ulong,
            boolean,
            one,
            zero,
            record_bytes,
            pointer,
            invocation,
            atomic,
        }
    }

    fn append(
        &mut self,
        out: &mut Vec<Instruction>,
        opcode: Op,
        result_type: Word,
        operands: Vec<Operand>,
    ) -> Word {
        let id = self.edit.fresh_id();
        out.push(inst(opcode, Some(result_type), Some(id), operands));
        id
    }

    fn begin_record(&mut self, out: &mut Vec<Instruction>) -> (Word, Word) {
        let count = if let Some((scope, semantics, offset)) = self.atomic {
            let address = self.append(
                out,
                Op::IAdd,
                self.ulong,
                vec![Operand::IdRef(self.base), Operand::IdRef(offset)],
            );
            let pointer = self.append(
                out,
                Op::ConvertUToPtr,
                self.pointer,
                vec![Operand::IdRef(address)],
            );
            self.append(
                out,
                Op::AtomicIAdd,
                self.uint,
                vec![
                    Operand::IdRef(pointer),
                    Operand::IdScope(scope),
                    Operand::IdMemorySemantics(semantics),
                    Operand::IdRef(self.one),
                ],
            )
        } else {
            self.append(out, Op::Load, self.uint, vec![Operand::IdRef(self.counter)])
        };
        let valid = self.append(
            out,
            Op::ULessThan,
            self.boolean,
            vec![Operand::IdRef(count), Operand::IdRef(self.capacity)],
        );
        let slot = self.append(
            out,
            Op::Select,
            self.uint,
            vec![
                Operand::IdRef(valid),
                Operand::IdRef(count),
                Operand::IdRef(self.capacity),
            ],
        );
        let offset = self.append(
            out,
            Op::IMul,
            self.uint,
            vec![Operand::IdRef(slot), Operand::IdRef(self.record_bytes)],
        );
        let offset = self.append(out, Op::UConvert, self.ulong, vec![Operand::IdRef(offset)]);
        let address = self.append(
            out,
            Op::IAdd,
            self.ulong,
            vec![Operand::IdRef(self.base), Operand::IdRef(offset)],
        );
        (count, address)
    }

    fn finish_record(&mut self, out: &mut Vec<Instruction>, count: Word) {
        if self.atomic.is_some() {
            return;
        }
        let next = self.append(
            out,
            Op::IAdd,
            self.uint,
            vec![Operand::IdRef(count), Operand::IdRef(self.one)],
        );
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![Operand::IdRef(self.counter), Operand::IdRef(next)],
        ));
    }

    fn write_invocation(&mut self, out: &mut Vec<Instruction>, address: Word) {
        let Some(variable) = self.invocation else {
            return;
        };
        let value = self.append(out, Op::Load, self.uint, vec![Operand::IdRef(variable)]);
        let wire = self.append(
            out,
            Op::IAdd,
            self.uint,
            vec![Operand::IdRef(value), Operand::IdRef(self.one)],
        );
        self.store_word(out, address, INVOCATION_WORD, wire);
    }

    fn emit(
        &mut self,
        out: &mut Vec<Instruction>,
        info: ScalarInfo,
        result_id: Word,
        tag: u32,
    ) -> Result<()> {
        let (count, address) = self.begin_record(out);
        let tag_id = self.edit.constant_u32(tag);
        self.store_word(out, address, 0, tag_id);
        self.write_invocation(out, address);
        let words = self.payload_words(out, info, result_id);
        if words.len() as u32 > MAX_PAYLOAD_WORDS {
            return Err(Error::LayoutOverflow);
        }
        for (index, word) in words.into_iter().enumerate() {
            self.store_word(out, address, PAYLOAD_WORD + index as u32, word);
        }
        self.finish_record(out, count);
        Ok(())
    }

    fn emit_marker(
        &mut self,
        out: &mut Vec<Instruction>,
        kind: BarrierKind,
        signature: BarrierSignature,
    ) {
        let (count, address) = self.begin_record(out);
        let tag_id = self.edit.constant_u32(BARRIER_TAG);
        self.store_word(out, address, 0, tag_id);
        self.write_invocation(out, address);
        let kind_id = self.edit.constant_u32(kind.wire());
        self.store_word(out, address, PAYLOAD_WORD, kind_id);
        let execution = signature
            .execution_scope
            .map_or(0, |scope| scope.wrapping_add(1));
        let memory = signature
            .memory_scope
            .map_or(0, |scope| scope.wrapping_add(1));
        let execution_id = self.edit.constant_u32(execution);
        self.store_word(out, address, PAYLOAD_WORD + 1, execution_id);
        let memory_id = self.edit.constant_u32(memory);
        self.store_word(out, address, PAYLOAD_WORD + 2, memory_id);
        let semantics_id = self.edit.constant_u32(signature.semantics);
        self.store_word(out, address, PAYLOAD_WORD + 3, semantics_id);
        self.finish_record(out, count);
    }

    fn payload_words(
        &mut self,
        out: &mut Vec<Instruction>,
        info: ScalarInfo,
        result_id: Word,
    ) -> Vec<Word> {
        let mut words = Vec::new();
        for component in 0..info.components {
            let scalar = if info.components == 1 {
                result_id
            } else {
                self.append(
                    out,
                    Op::CompositeExtract,
                    info.component_type,
                    vec![Operand::IdRef(result_id), Operand::LiteralBit32(component)],
                )
            };
            match info.kind {
                ScalarKind::Bool => words.push(self.append(
                    out,
                    Op::Select,
                    self.uint,
                    vec![
                        Operand::IdRef(scalar),
                        Operand::IdRef(self.one),
                        Operand::IdRef(self.zero),
                    ],
                )),
                ScalarKind::Uint32 => words.push(scalar),
                ScalarKind::Int32 | ScalarKind::Float32 => {
                    let word =
                        self.append(out, Op::Bitcast, self.uint, vec![Operand::IdRef(scalar)]);
                    words.push(word);
                }
                ScalarKind::Int16 => {
                    let wide_type = self.edit.type_int(32, true);
                    let wide =
                        self.append(out, Op::SConvert, wide_type, vec![Operand::IdRef(scalar)]);
                    let word = self.append(out, Op::Bitcast, self.uint, vec![Operand::IdRef(wide)]);
                    words.push(word);
                }
                ScalarKind::Uint16 => {
                    let word =
                        self.append(out, Op::UConvert, self.uint, vec![Operand::IdRef(scalar)]);
                    words.push(word);
                }
                ScalarKind::Float16 => {
                    let float_type = self.edit.type_float(32);
                    let float =
                        self.append(out, Op::FConvert, float_type, vec![Operand::IdRef(scalar)]);
                    let word =
                        self.append(out, Op::Bitcast, self.uint, vec![Operand::IdRef(float)]);
                    words.push(word);
                }
                ScalarKind::BFloat16
                | ScalarKind::Float8E4M3
                | ScalarKind::Float8E5M2
                | ScalarKind::Float6E2M3
                | ScalarKind::Float6E3M2
                | ScalarKind::Float4E2M1
                | ScalarKind::Float8E8M0
                | ScalarKind::MxInt8 => {
                    let float_type = self.edit.type_float(32);
                    let float =
                        self.append(out, Op::FConvert, float_type, vec![Operand::IdRef(scalar)]);
                    let word =
                        self.append(out, Op::Bitcast, self.uint, vec![Operand::IdRef(float)]);
                    words.push(word);
                }
                ScalarKind::Uint64 => {
                    words.extend(self.split_u64(out, scalar));
                }
                ScalarKind::Int64 | ScalarKind::Float64 => {
                    let bits =
                        self.append(out, Op::Bitcast, self.ulong, vec![Operand::IdRef(scalar)]);
                    words.extend(self.split_u64(out, bits));
                }
            }
        }
        words
    }

    fn split_u64(&mut self, out: &mut Vec<Instruction>, value: Word) -> [Word; 2] {
        let low = self.append(out, Op::UConvert, self.uint, vec![Operand::IdRef(value)]);
        let shift = self.edit.constant_u64(32);
        let high = self.append(
            out,
            Op::ShiftRightLogical,
            self.ulong,
            vec![Operand::IdRef(value), Operand::IdRef(shift)],
        );
        let high = self.append(out, Op::UConvert, self.uint, vec![Operand::IdRef(high)]);
        [low, high]
    }

    fn store_word(&mut self, out: &mut Vec<Instruction>, address: Word, word: u32, value: Word) {
        let address = if word == 0 {
            address
        } else {
            let offset = self.edit.constant_u64(u64::from(word).saturating_mul(4));
            self.append(
                out,
                Op::IAdd,
                self.ulong,
                vec![Operand::IdRef(address), Operand::IdRef(offset)],
            )
        };
        let pointer = self.append(
            out,
            Op::ConvertUToPtr,
            self.pointer,
            vec![Operand::IdRef(address)],
        );
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![
                Operand::IdRef(pointer),
                Operand::IdRef(value),
                Operand::MemoryAccess(MemoryAccess::ALIGNED),
                Operand::LiteralBit32(4),
            ],
        ));
    }
}

fn create_active_variable(edit: &mut EditModule, entry: Word) -> Word {
    let boolean = edit.type_bool();
    let false_value = edit.constant_bool(false);
    let pointer = edit.type_pointer(StorageClass::Private, boolean);
    let active = edit.fresh_id();
    edit.module.types_global_values.push(inst(
        Op::Variable,
        Some(pointer),
        Some(active),
        vec![
            Operand::StorageClass(StorageClass::Private),
            Operand::IdRef(false_value),
        ],
    ));
    if edit.version_at_least(1, 4) {
        edit.append_entry_point_interface(entry, active);
    }
    active
}

fn create_invocation_variable(edit: &mut EditModule, entry: Word) -> Word {
    let uint = edit.type_int(32, false);
    let zero = edit.constant_u32(0);
    let pointer = edit.type_pointer(StorageClass::Private, uint);
    let variable = edit.fresh_id();
    edit.module.types_global_values.push(inst(
        Op::Variable,
        Some(pointer),
        Some(variable),
        vec![
            Operand::StorageClass(StorageClass::Private),
            Operand::IdRef(zero),
        ],
    ));
    if edit.version_at_least(1, 4) {
        edit.append_entry_point_interface(entry, variable);
    }
    variable
}

fn gate_recordings(
    edit: &mut EditModule,
    active: Word,
    mut emissions: HashMap<(usize, usize, usize), Vec<Instruction>>,
) {
    if emissions.is_empty() {
        return;
    }
    let boolean = edit.type_bool();
    for function_index in 0..edit.module.functions.len() {
        if !emissions
            .keys()
            .any(|(function, _, _)| *function == function_index)
        {
            continue;
        }
        let mut old_blocks = std::mem::take(&mut edit.module.functions[function_index].blocks);
        let mut new_blocks = Vec::with_capacity(old_blocks.len());
        let mut label_map = BTreeMap::new();
        for (block_index, block) in old_blocks.drain(..).enumerate() {
            let original_label = block
                .label
                .as_ref()
                .and_then(|label| label.result_id)
                .expect("parsed SPIR-V block carries a label");
            let mut current_label = original_label;
            let mut current = Vec::new();
            for (instruction_index, instruction) in block.instructions.into_iter().enumerate() {
                current.push(instruction);
                let Some(code) =
                    emissions.remove(&(function_index, block_index, instruction_index))
                else {
                    continue;
                };
                if code.is_empty() {
                    continue;
                }
                let load = edit.fresh_id();
                let emit_label = edit.fresh_id();
                let merge_label = edit.fresh_id();
                current.push(inst(
                    Op::Load,
                    Some(boolean),
                    Some(load),
                    vec![Operand::IdRef(active)],
                ));
                current.push(inst(
                    Op::SelectionMerge,
                    None,
                    None,
                    vec![
                        Operand::IdRef(merge_label),
                        Operand::SelectionControl(SelectionControl::NONE),
                    ],
                ));
                current.push(inst(
                    Op::BranchConditional,
                    None,
                    None,
                    vec![
                        Operand::IdRef(load),
                        Operand::IdRef(emit_label),
                        Operand::IdRef(merge_label),
                    ],
                ));
                new_blocks.push(Block {
                    label: Some(inst(Op::Label, None, Some(current_label), vec![])),
                    instructions: std::mem::take(&mut current),
                });
                let mut emitted = code;
                emitted.push(inst(
                    Op::Branch,
                    None,
                    None,
                    vec![Operand::IdRef(merge_label)],
                ));
                new_blocks.push(Block {
                    label: Some(inst(Op::Label, None, Some(emit_label), vec![])),
                    instructions: emitted,
                });
                current_label = merge_label;
            }
            new_blocks.push(Block {
                label: Some(inst(Op::Label, None, Some(current_label), vec![])),
                instructions: current,
            });
            label_map.insert(original_label, current_label);
        }
        for block in &mut new_blocks {
            for instruction in &mut block.instructions {
                if instruction.class.opcode != Op::Phi {
                    continue;
                }
                for pair in instruction.operands.chunks_mut(2) {
                    if let Some(Operand::IdRef(label)) = pair.get_mut(1)
                        && let Some(replacement) = label_map.get(label)
                    {
                        *label = *replacement;
                    }
                }
            }
        }
        edit.module.functions[function_index].blocks = new_blocks;
    }
}

fn install_guard(edit: &mut EditModule, entry: Word, guard: &[Instruction]) -> Result<()> {
    let function_index = edit
        .module
        .functions
        .iter()
        .position(|function| function.def_id() == Some(entry))
        .ok_or(Error::TraceEntry { function: entry })?;
    let first = edit.module.functions[function_index]
        .blocks
        .first_mut()
        .ok_or(Error::TraceEntry { function: entry })?;
    let insert_at = first
        .instructions
        .iter()
        .rposition(|instruction| matches!(instruction.class.opcode, Op::Variable | Op::Phi))
        .map_or(0, |index| index + 1);
    first
        .instructions
        .splice(insert_at..insert_at, guard.iter().cloned());
    Ok(())
}

fn load_input(
    edit: &mut EditModule,
    out: &mut Vec<Instruction>,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    entry: Word,
    built_in: BuiltIn,
) -> Result<(Word, Word)> {
    let (variable, type_id) = acquire_input(edit, types, decorations, entry, built_in)?;
    let value = emit(
        edit,
        out,
        Op::Load,
        Some(type_id),
        vec![Operand::IdRef(variable)],
    );
    Ok((value, type_id))
}

fn as_u32(
    edit: &mut EditModule,
    out: &mut Vec<Instruction>,
    types: &TypeIndex,
    value: Word,
    type_id: Word,
) -> Word {
    if matches!(
        types.node(type_id),
        Some(TypeNode::Int {
            width: 32,
            signed: true
        })
    ) {
        let uint = edit.type_int(32, false);
        emit(
            edit,
            out,
            Op::Bitcast,
            Some(uint),
            vec![Operand::IdRef(value)],
        )
    } else {
        value
    }
}

fn compare_u32(
    edit: &mut EditModule,
    out: &mut Vec<Instruction>,
    types: &TypeIndex,
    boolean: Word,
    value: Word,
    type_id: Word,
    target: u32,
) -> Word {
    let value = as_u32(edit, out, types, value, type_id);
    let constant = edit.constant_u32(target);
    emit(
        edit,
        out,
        Op::IEqual,
        Some(boolean),
        vec![Operand::IdRef(value), Operand::IdRef(constant)],
    )
}

fn compare_input_u32(
    edit: &mut EditModule,
    out: &mut Vec<Instruction>,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    entry: Word,
    boolean: Word,
    built_in: BuiltIn,
    target: u32,
) -> Result<Word> {
    let (value, type_id) = load_input(edit, out, types, decorations, entry, built_in)?;
    Ok(compare_u32(
        edit, out, types, boolean, value, type_id, target,
    ))
}

fn compare_builtin_point(
    edit: &mut EditModule,
    out: &mut Vec<Instruction>,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    entry: Word,
    boolean: Word,
    built_in: BuiltIn,
    points: [u32; 3],
) -> Result<Word> {
    let (value, type_id) = load_input(edit, out, types, decorations, entry, built_in)?;
    let component_type = match types.node(type_id) {
        Some(TypeNode::Vector { component, .. }) => *component,
        _ => edit.type_int(32, false),
    };
    let mut combined: Option<Word> = None;
    for (component, target) in points.into_iter().enumerate() {
        let component_value = emit(
            edit,
            out,
            Op::CompositeExtract,
            Some(component_type),
            vec![
                Operand::IdRef(value),
                Operand::LiteralBit32(component as u32),
            ],
        );
        let matches = compare_u32(
            edit,
            out,
            types,
            boolean,
            component_value,
            component_type,
            target,
        );
        combined = Some(match combined {
            None => matches,
            Some(previous) => emit(
                edit,
                out,
                Op::LogicalAnd,
                Some(boolean),
                vec![Operand::IdRef(previous), Operand::IdRef(matches)],
            ),
        });
    }
    Ok(combined.expect("invocation point compares three components"))
}

fn build_guard(
    edit: &mut EditModule,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    entry: Word,
    active: Word,
    invocation_variable: Option<Word>,
    scope: TraceScope,
) -> Result<Vec<Instruction>> {
    let mut out = Vec::new();
    let boolean = edit.type_bool();
    let condition = match scope {
        TraceScope::Invocation(invocation) => match invocation {
            Invocation::Vertex { vertex, instance } => {
                let vertex_match = compare_input_u32(
                    edit,
                    &mut out,
                    types,
                    decorations,
                    entry,
                    boolean,
                    BuiltIn::VertexIndex,
                    vertex,
                )?;
                let instance_match = compare_input_u32(
                    edit,
                    &mut out,
                    types,
                    decorations,
                    entry,
                    boolean,
                    BuiltIn::InstanceIndex,
                    instance,
                )?;
                emit(
                    edit,
                    &mut out,
                    Op::LogicalAnd,
                    Some(boolean),
                    vec![Operand::IdRef(vertex_match), Operand::IdRef(instance_match)],
                )
            }
            Invocation::TessellationControl { patch, vertex } => {
                let patch_match = compare_input_u32(
                    edit,
                    &mut out,
                    types,
                    decorations,
                    entry,
                    boolean,
                    BuiltIn::PrimitiveId,
                    patch,
                )?;
                let vertex_match = compare_input_u32(
                    edit,
                    &mut out,
                    types,
                    decorations,
                    entry,
                    boolean,
                    BuiltIn::InvocationId,
                    vertex,
                )?;
                emit(
                    edit,
                    &mut out,
                    Op::LogicalAnd,
                    Some(boolean),
                    vec![Operand::IdRef(patch_match), Operand::IdRef(vertex_match)],
                )
            }
            Invocation::TessellationEvaluation { patch, coord } => {
                let patch_match = compare_input_u32(
                    edit,
                    &mut out,
                    types,
                    decorations,
                    entry,
                    boolean,
                    BuiltIn::PrimitiveId,
                    patch,
                )?;
                let (coord_value, _) = load_input(
                    edit,
                    &mut out,
                    types,
                    decorations,
                    entry,
                    BuiltIn::TessCoord,
                )?;
                let component_type = edit.type_float(32);
                let epsilon = edit.constant_f32(1e-6);
                let negative_epsilon = edit.constant_f32(-1e-6);
                let mut combined = patch_match;
                for (component, target) in coord.into_iter().enumerate() {
                    let value = emit(
                        edit,
                        &mut out,
                        Op::CompositeExtract,
                        Some(component_type),
                        vec![
                            Operand::IdRef(coord_value),
                            Operand::LiteralBit32(component as u32),
                        ],
                    );
                    let expected = edit.constant_f32(target);
                    let difference = emit(
                        edit,
                        &mut out,
                        Op::FSub,
                        Some(component_type),
                        vec![Operand::IdRef(value), Operand::IdRef(expected)],
                    );
                    let upper = emit(
                        edit,
                        &mut out,
                        Op::FOrdLessThanEqual,
                        Some(boolean),
                        vec![Operand::IdRef(difference), Operand::IdRef(epsilon)],
                    );
                    let lower = emit(
                        edit,
                        &mut out,
                        Op::FOrdGreaterThanEqual,
                        Some(boolean),
                        vec![Operand::IdRef(difference), Operand::IdRef(negative_epsilon)],
                    );
                    let matches = emit(
                        edit,
                        &mut out,
                        Op::LogicalAnd,
                        Some(boolean),
                        vec![Operand::IdRef(upper), Operand::IdRef(lower)],
                    );
                    combined = emit(
                        edit,
                        &mut out,
                        Op::LogicalAnd,
                        Some(boolean),
                        vec![Operand::IdRef(combined), Operand::IdRef(matches)],
                    );
                }
                combined
            }
            Invocation::Geometry {
                primitive,
                invocation,
            } => {
                let primitive_match = compare_input_u32(
                    edit,
                    &mut out,
                    types,
                    decorations,
                    entry,
                    boolean,
                    BuiltIn::PrimitiveId,
                    primitive,
                )?;
                let invocation_match = compare_input_u32(
                    edit,
                    &mut out,
                    types,
                    decorations,
                    entry,
                    boolean,
                    BuiltIn::InvocationId,
                    invocation,
                )?;
                emit(
                    edit,
                    &mut out,
                    Op::LogicalAnd,
                    Some(boolean),
                    vec![
                        Operand::IdRef(primitive_match),
                        Operand::IdRef(invocation_match),
                    ],
                )
            }
            Invocation::Fragment { x, y } => {
                let (coord_var, coord_type) =
                    acquire_input(edit, types, decorations, entry, BuiltIn::FragCoord)?;
                let coord = emit(
                    edit,
                    &mut out,
                    Op::Load,
                    Some(coord_type),
                    vec![Operand::IdRef(coord_var)],
                );
                let component_type = edit.type_float(32);
                let coord_x = emit(
                    edit,
                    &mut out,
                    Op::CompositeExtract,
                    Some(component_type),
                    vec![Operand::IdRef(coord), Operand::LiteralBit32(0)],
                );
                let coord_y = emit(
                    edit,
                    &mut out,
                    Op::CompositeExtract,
                    Some(component_type),
                    vec![Operand::IdRef(coord), Operand::LiteralBit32(1)],
                );
                let x0 = edit.constant_f32(x as f32);
                let x1 = edit.constant_f32(x as f32 + 1.0);
                let y0 = edit.constant_f32(y as f32);
                let y1 = edit.constant_f32(y as f32 + 1.0);
                let x_ge = emit(
                    edit,
                    &mut out,
                    Op::FOrdGreaterThanEqual,
                    Some(boolean),
                    vec![Operand::IdRef(coord_x), Operand::IdRef(x0)],
                );
                let x_lt = emit(
                    edit,
                    &mut out,
                    Op::FOrdLessThan,
                    Some(boolean),
                    vec![Operand::IdRef(coord_x), Operand::IdRef(x1)],
                );
                let y_ge = emit(
                    edit,
                    &mut out,
                    Op::FOrdGreaterThanEqual,
                    Some(boolean),
                    vec![Operand::IdRef(coord_y), Operand::IdRef(y0)],
                );
                let y_lt = emit(
                    edit,
                    &mut out,
                    Op::FOrdLessThan,
                    Some(boolean),
                    vec![Operand::IdRef(coord_y), Operand::IdRef(y1)],
                );
                let x_match = emit(
                    edit,
                    &mut out,
                    Op::LogicalAnd,
                    Some(boolean),
                    vec![Operand::IdRef(x_ge), Operand::IdRef(x_lt)],
                );
                let y_match = emit(
                    edit,
                    &mut out,
                    Op::LogicalAnd,
                    Some(boolean),
                    vec![Operand::IdRef(y_ge), Operand::IdRef(y_lt)],
                );
                emit(
                    edit,
                    &mut out,
                    Op::LogicalAnd,
                    Some(boolean),
                    vec![Operand::IdRef(x_match), Operand::IdRef(y_match)],
                )
            }
            Invocation::Compute { x, y, z }
            | Invocation::Task { x, y, z }
            | Invocation::Mesh { x, y, z }
            | Invocation::Object { x, y, z }
            | Invocation::Tile { x, y, z } => compare_builtin_point(
                edit,
                &mut out,
                types,
                decorations,
                entry,
                boolean,
                BuiltIn::GlobalInvocationId,
                [x, y, z],
            )?,
            Invocation::Ray { x, y, z, .. } => compare_builtin_point(
                edit,
                &mut out,
                types,
                decorations,
                entry,
                boolean,
                BuiltIn::LaunchIdKHR,
                [x, y, z],
            )?,
        },
        TraceScope::Workgroup { workgroup } => compare_builtin_point(
            edit,
            &mut out,
            types,
            decorations,
            entry,
            boolean,
            BuiltIn::WorkgroupId,
            workgroup,
        )?,
    };
    out.push(inst(
        Op::Store,
        None,
        None,
        vec![Operand::IdRef(active), Operand::IdRef(condition)],
    ));
    if let Some(variable) = invocation_variable {
        let (value, type_id) = load_input(
            edit,
            &mut out,
            types,
            decorations,
            entry,
            BuiltIn::LocalInvocationIndex,
        )?;
        let value = as_u32(edit, &mut out, types, value, type_id);
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![Operand::IdRef(variable), Operand::IdRef(value)],
        ));
    }
    Ok(out)
}

fn emit(
    edit: &mut EditModule,
    out: &mut Vec<Instruction>,
    opcode: Op,
    result_type: Option<Word>,
    operands: Vec<Operand>,
) -> Word {
    let id = edit.fresh_id();
    out.push(inst(opcode, result_type, Some(id), operands));
    id
}

fn acquire_input(
    edit: &mut EditModule,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    entry: Word,
    built_in: BuiltIn,
) -> Result<(Word, Word)> {
    let existing = types.variables.keys().copied().find(|variable| {
        decorations.built_in(*variable) == Some(built_in)
            && types
                .variables
                .get(variable)
                .is_some_and(|(_, storage)| *storage == StorageClass::Input)
    });
    if let Some(variable) = existing {
        let (pointer_type, _) = types
            .variables
            .get(&variable)
            .expect("located input variable");
        let pointee = types
            .pointee(*pointer_type)
            .ok_or(Error::TraceInput { variable })?;
        return Ok((variable, pointee));
    }
    let pointee = match built_in {
        BuiltIn::FragCoord => {
            let float = edit.type_float(32);
            edit.type_vector(float, 4)
        }
        BuiltIn::TessCoord => {
            let float = edit.type_float(32);
            edit.type_vector(float, 3)
        }
        BuiltIn::GlobalInvocationId | BuiltIn::LaunchIdKHR | BuiltIn::WorkgroupId => {
            let uint = edit.type_int(32, false);
            edit.type_vector(uint, 3)
        }
        BuiltIn::VertexIndex
        | BuiltIn::InstanceIndex
        | BuiltIn::PrimitiveId
        | BuiltIn::InvocationId
        | BuiltIn::LocalInvocationIndex => edit.type_int(32, false),
        _ => unreachable!("trace guard only requests fixed builtins"),
    };
    let pointer = edit.type_pointer(StorageClass::Input, pointee);
    let variable = edit.add_global_variable(pointer, StorageClass::Input);
    edit.add_decoration(
        variable,
        Decoration::BuiltIn,
        vec![Operand::BuiltIn(built_in)],
    );
    edit.append_entry_point_interface(entry, variable);
    Ok((variable, pointee))
}

pub fn decode_records(
    points: &[TracePoint],
    bytes: &[u8],
    capacity: u32,
) -> Result<(Vec<TraceRecord>, bool)> {
    let needed = (capacity as usize + 1) * RECORD_BYTES as usize;
    if bytes.len() < needed {
        return Err(Error::TraceBuffer {
            bytes: bytes.len(),
            capacity,
            needed,
        });
    }
    let mut records = Vec::new();
    for slot in 0..capacity {
        let base = slot as usize * RECORD_BYTES as usize;
        let tag = read_u32(bytes, base);
        if tag == SENTINEL {
            break;
        }
        let invocation = decode_invocation(read_u32(bytes, base + INVOCATION_WORD as usize * 4));
        if tag == BARRIER_TAG {
            let wire = read_u32(bytes, base + PAYLOAD_WORD as usize * 4);
            let kind =
                BarrierKind::from_wire(wire).ok_or(Error::TraceMarker { slot, kind: wire })?;
            let scope = |word: u32| -> Option<u32> {
                let value = read_u32(bytes, base + (PAYLOAD_WORD + word) as usize * 4);
                match value {
                    SENTINEL | 0 => None,
                    encoded => Some(encoded - 1),
                }
            };
            let execution_scope = scope(1);
            let memory_scope = scope(2);
            let semantics_word = read_u32(bytes, base + (PAYLOAD_WORD + 3) as usize * 4);
            let semantics = if semantics_word == SENTINEL {
                0
            } else {
                semantics_word
            };
            records.push(TraceRecord::barrier_with(
                invocation,
                kind,
                BarrierSignature {
                    execution_scope,
                    memory_scope,
                    semantics,
                },
            ));
            continue;
        }
        let point = points.get(tag as usize).ok_or(Error::TraceRecord {
            slot,
            tag,
            points: points.len() as u32,
        })?;
        let mut words = Vec::with_capacity(point.words() as usize);
        for index in 0..point.words() {
            let offset = base + (PAYLOAD_WORD + index) as usize * 4;
            words.push(read_u32(bytes, offset));
        }
        records.push(TraceRecord::point(
            invocation,
            tag,
            decode_values(point, &words),
        ));
    }
    let scratch = capacity as usize * RECORD_BYTES as usize;
    let truncated = read_u32(bytes, scratch) != SENTINEL;
    Ok((records, truncated))
}

fn decode_values(point: &TracePoint, words: &[u32]) -> Vec<ScalarValue> {
    let mut values = Vec::with_capacity(point.components as usize);
    for component in 0..point.components as usize {
        let value = match point.kind {
            ScalarKind::Bool => ScalarValue::Bool(words[component] != 0),
            ScalarKind::Int16 => ScalarValue::Int16(words[component] as i32 as i16),
            ScalarKind::Uint16 => ScalarValue::Uint16(words[component] as u16),
            ScalarKind::Int32 => ScalarValue::Int32(words[component] as i32),
            ScalarKind::Uint32 => ScalarValue::Uint32(words[component]),
            ScalarKind::Float16 => ScalarValue::Float16(f32::from_bits(words[component])),
            ScalarKind::Float32 => ScalarValue::Float32(f32::from_bits(words[component])),
            ScalarKind::BFloat16
            | ScalarKind::Float8E4M3
            | ScalarKind::Float8E5M2
            | ScalarKind::Float6E2M3
            | ScalarKind::Float6E3M2
            | ScalarKind::Float4E2M1
            | ScalarKind::Float8E8M0
            | ScalarKind::MxInt8 => ScalarValue::Float32(f32::from_bits(words[component])),
            ScalarKind::Int64 => {
                let bits =
                    u64::from(words[component * 2]) | (u64::from(words[component * 2 + 1]) << 32);
                ScalarValue::Int64(bits as i64)
            }
            ScalarKind::Uint64 => ScalarValue::Uint64(
                u64::from(words[component * 2]) | (u64::from(words[component * 2 + 1]) << 32),
            ),
            ScalarKind::Float64 => ScalarValue::Float64(f64::from_bits(
                u64::from(words[component * 2]) | (u64::from(words[component * 2 + 1]) << 32),
            )),
        };
        values.push(value);
    }
    values
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("trace buffer holds whole records"),
    )
}
