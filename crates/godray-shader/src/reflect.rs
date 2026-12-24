use std::collections::{BTreeSet, HashMap, HashSet};

use rspirv::binary::Disassemble;
use rspirv::dr::{Instruction, Module, Operand};
use rspirv::spirv::{Decoration, Dim, ExecutionMode, ExecutionModel, Op, StorageClass};

use crate::access::commutative_atomic;
use crate::binding::{ArrayShape, Binding, BindingKind, WriteMode};
use crate::cooperative;
use crate::error::{Error, Result};
use crate::heap::{HeapBinding, collect_heap_bindings};
use crate::interface::{ScalarKind, ScalarType};
use crate::layout::{LayoutMember, LayoutType};
use crate::rewrite::{
    ConstantIndex, DecorationIndex, PreservedEdits, TypeIndex, TypeNode, id_ref,
    load_analysis_module, peel_array,
};

const MAX_TYPE_DEPTH: u32 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ShaderStage {
    Vertex,
    Fragment,
    Compute,
    Geometry,
    Task,
    Mesh,
    Object,
    Tile,
    TessellationControl,
    TessellationEvaluation,
    RayGeneration,
    Intersection,
    AnyHit,
    ClosestHit,
    Miss,
    Callable,
    Node,
}

impl ShaderStage {
    pub fn name(self) -> &'static str {
        match self {
            ShaderStage::Vertex => "vertex",
            ShaderStage::Fragment => "fragment",
            ShaderStage::Compute => "compute",
            ShaderStage::Geometry => "geometry",
            ShaderStage::Task => "task",
            ShaderStage::Mesh => "mesh",
            ShaderStage::Object => "object",
            ShaderStage::Tile => "tile",
            ShaderStage::TessellationControl => "tessellation control",
            ShaderStage::TessellationEvaluation => "tessellation evaluation",
            ShaderStage::RayGeneration => "ray generation",
            ShaderStage::Intersection => "intersection",
            ShaderStage::AnyHit => "any hit",
            ShaderStage::ClosestHit => "closest hit",
            ShaderStage::Miss => "miss",
            ShaderStage::Callable => "callable",
            ShaderStage::Node => "node",
        }
    }

    pub const fn vulkan_flag(self) -> u32 {
        match self {
            ShaderStage::Vertex => 0x1,
            ShaderStage::TessellationControl => 0x2,
            ShaderStage::TessellationEvaluation => 0x4,
            ShaderStage::Geometry => 0x8,
            ShaderStage::Fragment => 0x10,
            ShaderStage::Compute => 0x20,
            ShaderStage::Task => 0x40,
            ShaderStage::Mesh => 0x80,
            ShaderStage::Object | ShaderStage::Tile => {
                panic!("Metal-only shader stage has no Vulkan stage flag")
            }
            ShaderStage::Node => panic!("Direct3D work graph node has no Vulkan stage flag"),
            ShaderStage::RayGeneration => 0x100,
            ShaderStage::AnyHit => 0x200,
            ShaderStage::ClosestHit => 0x400,
            ShaderStage::Miss => 0x800,
            ShaderStage::Intersection => 0x1000,
            ShaderStage::Callable => 0x2000,
        }
    }

    pub fn from_vulkan_flag(flag: u32) -> Option<Self> {
        Some(match flag {
            0x1 => ShaderStage::Vertex,
            0x2 => ShaderStage::TessellationControl,
            0x4 => ShaderStage::TessellationEvaluation,
            0x8 => ShaderStage::Geometry,
            0x10 => ShaderStage::Fragment,
            0x20 => ShaderStage::Compute,
            0x40 => ShaderStage::Task,
            0x80 => ShaderStage::Mesh,
            0x100 => ShaderStage::RayGeneration,
            0x200 => ShaderStage::AnyHit,
            0x400 => ShaderStage::ClosestHit,
            0x800 => ShaderStage::Miss,
            0x1000 => ShaderStage::Intersection,
            0x2000 => ShaderStage::Callable,
            _ => return None,
        })
    }

    pub(crate) fn from_execution_model(model: ExecutionModel) -> Self {
        match model {
            ExecutionModel::Vertex => ShaderStage::Vertex,
            ExecutionModel::TessellationControl => ShaderStage::TessellationControl,
            ExecutionModel::TessellationEvaluation => ShaderStage::TessellationEvaluation,
            ExecutionModel::Geometry => ShaderStage::Geometry,
            ExecutionModel::Fragment => ShaderStage::Fragment,
            ExecutionModel::GLCompute | ExecutionModel::Kernel => ShaderStage::Compute,
            ExecutionModel::TaskNV | ExecutionModel::TaskEXT => ShaderStage::Task,
            ExecutionModel::MeshNV | ExecutionModel::MeshEXT => ShaderStage::Mesh,
            ExecutionModel::RayGenerationKHR => ShaderStage::RayGeneration,
            ExecutionModel::IntersectionKHR => ShaderStage::Intersection,
            ExecutionModel::AnyHitKHR => ShaderStage::AnyHit,
            ExecutionModel::ClosestHitKHR => ShaderStage::ClosestHit,
            ExecutionModel::MissKHR => ShaderStage::Miss,
            ExecutionModel::CallableKHR => ShaderStage::Callable,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EntryPoint {
    pub name: String,
    pub stage: ShaderStage,
    pub workgroup_size: [u32; 3],
    pub interface: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushConstantBlock {
    pub variable: u32,
    pub name: String,
    pub bank: u32,
    pub member_offset: u32,
    pub layout: Option<LayoutType>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReflectedType {
    Scalar {
        scalar: ScalarType,
    },
    Vector {
        component: ScalarType,
        components: Option<u32>,
        id_count: bool,
    },
    CooperativeMatrix {
        component: Option<ScalarType>,
        scope: u32,
        rows: u32,
        columns: u32,
        usage: u32,
    },
    CooperativeVectorMatrix {
        component: cooperative::ComponentFormat,
        rows: u32,
        columns: u32,
        usage: u32,
    },
    Tensor {
        component: Option<ScalarType>,
        rank: Option<u32>,
        shape: Vec<u32>,
    },
}

impl ReflectedType {
    pub fn byte_size(&self) -> Option<u64> {
        match self {
            Self::Scalar { scalar } => Some(u64::from(scalar.bits().div_ceil(8))),
            Self::Vector {
                component,
                components,
                ..
            } => {
                let components = (*components)?;
                let bits = u64::from(component.bits()).checked_mul(u64::from(components))?;
                Some(bits.div_ceil(8))
            }
            Self::CooperativeMatrix {
                component,
                rows,
                columns,
                ..
            } => {
                let component = (*component)?;
                let bits = u64::from(component.bits())
                    .checked_mul(u64::from(*rows))?
                    .checked_mul(u64::from(*columns))?;
                Some(bits.div_ceil(8))
            }
            Self::CooperativeVectorMatrix {
                component,
                rows,
                columns,
                ..
            } => {
                let bits = u64::from(component.bits)
                    .checked_mul(u64::from(*rows))?
                    .checked_mul(u64::from(*columns))?;
                Some(bits.div_ceil(8))
            }
            Self::Tensor {
                component, shape, ..
            } => {
                let component = (*component)?;
                if shape.is_empty() {
                    return None;
                }
                let mut bits = u64::from(component.bits());
                for dimension in shape {
                    bits = bits.checked_mul(u64::from(*dimension))?;
                }
                Some(bits.div_ceil(8))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConstantData {
    pub id: u32,
    pub name: Option<String>,
    pub specialization: bool,
    pub element_bits: u32,
    pub elements: u32,
    pub utf8: bool,
    pub text: Option<String>,
}

#[derive(Debug)]
pub struct Reflection {
    pub entry_points: Vec<EntryPoint>,
    pub bindings: Vec<Binding>,
    pub heap_bindings: Vec<HeapBinding>,
    pub heap_complete: bool,
    pub push_constant_bytes: u32,
    pub push_constant_blocks: Vec<PushConstantBlock>,
    pub types: Vec<ReflectedType>,
    pub features: Vec<String>,
    pub constant_data: Vec<ConstantData>,
}

impl Reflection {
    pub fn parse(words: &[u32]) -> Result<Self> {
        if words.is_empty() {
            return Err(Error::Empty);
        }
        let analysis = load_analysis_module(words)?;
        let module = analysis.module;
        if module.memory_model.is_none() {
            return Err(Error::NoMemoryModel);
        }
        if module.entry_points.is_empty() {
            return Err(Error::NoEntryPoint);
        }
        let types = TypeIndex::collect_preserved(&module, Some(&analysis.edits));
        let reflected_types = collect_reflected_types(&types);
        let (names, member_names) = collect_names(&module);
        let constants = ConstantIndex::collect(&module, &DecorationIndex::collect(&module));
        let decorations = DecorationIndex::collect(&module);
        let local_sizes = collect_local_sizes(&module, &constants);
        let entry_points = collect_entry_points(&module, &local_sizes);
        let bindings = collect_bindings(
            &module,
            &types,
            &names,
            &member_names,
            &decorations,
            &constants,
        )?;
        let push_constant_bytes =
            collect_push_constant_bytes(&module, &types, &decorations, &constants)?;
        let push_constant_blocks =
            collect_push_constant_blocks(&types, &names, &member_names, &decorations, &constants);
        let (heap_bindings, heap_complete) = collect_heap_bindings(
            &module,
            &types,
            &names,
            &member_names,
            &decorations,
            &constants,
            analysis.edits.raw(),
        );
        let features = collect_features(&module, &analysis.edits, &types);
        let constant_data = collect_constant_data(&analysis.edits, &types, &names, &constants);
        Ok(Reflection {
            entry_points,
            bindings,
            heap_bindings,
            heap_complete,
            push_constant_bytes,
            push_constant_blocks,
            types: reflected_types,
            features,
            constant_data,
        })
    }

    pub fn bindings_of(&self, entry_point: usize) -> Option<Vec<&Binding>> {
        let entry = self.entry_points.get(entry_point)?;
        Some(
            self.bindings
                .iter()
                .filter(|binding| entry.interface.contains(&binding.variable))
                .collect(),
        )
    }

    pub fn heap_bindings_of(&self, entry_point: usize) -> Option<Vec<&HeapBinding>> {
        let entry = self.entry_points.get(entry_point)?;
        let selected: Vec<&HeapBinding> = self
            .heap_bindings
            .iter()
            .filter(|binding| entry.interface.contains(&binding.variable))
            .collect();
        if selected.is_empty() && !self.heap_bindings.is_empty() {
            return Some(self.heap_bindings.iter().collect());
        }
        Some(selected)
    }
}

fn float_scalar(width: u32, encoding: crate::interface::FloatEncoding) -> Option<ScalarType> {
    if encoding == crate::interface::FloatEncoding::Ieee {
        if matches!(width, 16 | 32 | 64) {
            Some(ScalarType {
                kind: ScalarKind::Float,
                width,
            })
        } else {
            None
        }
    } else if encoding.bits() == width {
        Some(ScalarType::from_float(encoding, width))
    } else {
        None
    }
}

fn layout_float_scalar(
    width: u32,
    encoding: crate::interface::FloatEncoding,
) -> Option<ScalarType> {
    float_scalar(width, encoding)
}

fn scalar_type_of(types: &TypeIndex, type_id: u32) -> Option<ScalarType> {
    match types.node(type_id)? {
        TypeNode::Bool => Some(ScalarType {
            kind: ScalarKind::Bool,
            width: 32,
        }),
        TypeNode::Int { width, signed } => Some(ScalarType {
            kind: if *signed {
                ScalarKind::SignedInt
            } else {
                ScalarKind::UnsignedInt
            },
            width: *width,
        }),
        TypeNode::Float { width, encoding } => float_scalar(*width, *encoding),
        _ => None,
    }
}

fn collect_reflected_types(types: &TypeIndex) -> Vec<ReflectedType> {
    let mut entries: Vec<(u32, ReflectedType)> = Vec::new();
    for (&type_id, node) in &types.nodes {
        let reflected = match node {
            TypeNode::Float { width, encoding }
                if *encoding != crate::interface::FloatEncoding::Ieee =>
            {
                let Some(scalar) = float_scalar(*width, *encoding) else {
                    continue;
                };
                ReflectedType::Scalar { scalar }
            }
            TypeNode::Vector { component, count }
                if *count > 4
                    || *count == 1
                    || matches!(
                        types.node(*component),
                        Some(TypeNode::Float { encoding, .. })
                            if *encoding != crate::interface::FloatEncoding::Ieee
                    ) =>
            {
                let Some(component) = scalar_type_of(types, *component) else {
                    continue;
                };
                ReflectedType::Vector {
                    component,
                    components: Some(*count),
                    id_count: false,
                }
            }
            TypeNode::CooperativeVector { component, count } => {
                let Some(component) = scalar_type_of(types, *component) else {
                    continue;
                };
                ReflectedType::Vector {
                    component,
                    components: (*count > 0).then_some(*count),
                    id_count: true,
                }
            }
            TypeNode::CooperativeMatrix {
                component,
                scope,
                rows,
                columns,
                usage,
            } => ReflectedType::CooperativeMatrix {
                component: scalar_type_of(types, *component),
                scope: *scope,
                rows: *rows,
                columns: *columns,
                usage: *usage,
            },
            TypeNode::CooperativeVectorMatrix {
                component,
                rows,
                columns,
                usage,
            } => {
                let Some(component) = cooperative::component_format(*component) else {
                    continue;
                };
                ReflectedType::CooperativeVectorMatrix {
                    component,
                    rows: *rows,
                    columns: *columns,
                    usage: *usage,
                }
            }
            TypeNode::TensorArm {
                element,
                rank,
                shape,
            } => ReflectedType::Tensor {
                component: scalar_type_of(types, *element),
                rank: *rank,
                shape: shape.clone(),
            },
            _ => continue,
        };
        entries.push((type_id, reflected));
    }
    entries.sort_by_key(|(type_id, _)| *type_id);
    entries
        .into_iter()
        .map(|(_, reflected)| reflected)
        .collect()
}

pub struct Disassembly {
    module: Module,
    replacements: HashMap<u32, (u16, String)>,
    capabilities: Vec<String>,
    decorations: Vec<String>,
    synthetic_types: HashSet<u32>,
    split_barrier_extension: bool,
    cooperative_matrix_maintenance1: bool,
}

impl Disassembly {
    pub fn parse(words: &[u32]) -> Result<Self> {
        if words.is_empty() {
            return Err(Error::Empty);
        }
        let analysis = load_analysis_module(words)?;
        let replacements = analysis
            .edits
            .raw_disassembly_entries()
            .map(|(id, opcode, text)| (id, (opcode, text)))
            .collect();
        let extensions: HashSet<&str> = analysis
            .module
            .extensions
            .iter()
            .filter_map(|instruction| match instruction.operands.as_slice() {
                [Operand::LiteralString(extension)] => Some(extension.as_str()),
                _ => None,
            })
            .collect();
        let cooperative_matrix_maintenance1 =
            extensions.contains("SPV_EXT_cooperative_matrix_maintenance1");
        let cooperative_matrix2 = extensions.contains("SPV_NV_cooperative_matrix2");
        let capabilities = analysis
            .edits
            .capability_instructions()
            .iter()
            .filter_map(|instruction| {
                let value = *instruction.get(1)?;
                let name = crate::raw::capability_feature(
                    value,
                    cooperative_matrix_maintenance1,
                    cooperative_matrix2,
                )?;
                Some(format!("OpCapability {name}"))
            })
            .collect();
        let mut decorations = Vec::new();
        for instruction in analysis.edits.decoration_instructions() {
            let Some(&header) = instruction.first() else {
                continue;
            };
            let opcode = (header & 0xffff) as u16;
            if (opcode as u32 == Op::Decorate as u32 || opcode as u32 == Op::DecorateId as u32)
                && instruction.len() >= 3
                && let Some(name) = crate::raw::decoration_name(instruction[2])
            {
                decorations.push(format!("OpDecorate %{} {name}", instruction[1]));
            }
        }
        let split_barrier_extension = extensions.contains("SPV_EXT_split_barrier");
        let synthetic_types = analysis.edits.synthetic_types().clone();
        Ok(Self {
            module: analysis.module,
            replacements,
            capabilities,
            decorations,
            synthetic_types,
            split_barrier_extension,
            cooperative_matrix_maintenance1,
        })
    }

    pub fn text(&self) -> String {
        let text = self.module.disassemble();
        let mut lines: Vec<String> = Vec::new();
        for line in text.split_inclusive('\n') {
            let trimmed = line.trim_start();
            if self
                .synthetic_types
                .iter()
                .any(|id| trimmed.starts_with(&format!("%{id} = OpTypeFloat ")))
            {
                continue;
            }
            let mut undef_line = false;
            let expected: Option<&[u16]> = if trimmed.contains("OpTypeOpaque") {
                Some(&[5387])
            } else if trimmed.contains("OpTypeFloat") {
                Some(&[22])
            } else if trimmed.contains("OpConstant ") || trimmed.contains("OpConstant\t") {
                Some(&[43])
            } else if trimmed.contains("OpSpecConstant ") || trimmed.contains("OpSpecConstant\t") {
                Some(&[50])
            } else if trimmed.contains("OpCooperativeMatrixLoadKHR") {
                Some(&[5450])
            } else if trimmed.contains("OpUndef") {
                undef_line = true;
                Some(&[])
            } else if trimmed.contains("OpCooperativeVectorOuterProductAccumulateNV") {
                Some(&[5454])
            } else if trimmed.contains("OpReturnValue") {
                Some(&[5121])
            } else {
                None
            };
            let replacement = if self.replacements.is_empty() {
                None
            } else if let Some(expected) = expected {
                trimmed
                    .split(|c: char| c.is_whitespace() || c == ',' || c == ')' || c == '(')
                    .filter_map(|token| {
                        token
                            .strip_prefix('%')
                            .and_then(|id| id.parse::<u32>().ok())
                            .and_then(|id| self.replacements.get(&id))
                    })
                    .find(|(opcode, _)| {
                        if undef_line {
                            !matches!(*opcode, 22 | 43 | 50 | 5387 | 5450 | 5454)
                        } else {
                            expected.contains(opcode)
                        }
                    })
                    .map(|(_, text)| text)
            } else {
                None
            };
            match replacement {
                Some(raw) => {
                    let mut replaced = raw.clone();
                    if line.ends_with('\n') {
                        replaced.push('\n');
                    }
                    lines.push(replaced);
                }
                None => lines.push(line.to_owned()),
            }
        }
        if !self.capabilities.is_empty() {
            let insert = lines
                .iter()
                .rposition(|line| line.trim_start().starts_with("OpCapability "))
                .map_or(0, |index| index + 1);
            for (offset, capability) in self.capabilities.iter().enumerate() {
                lines.insert(insert + offset, format!("{capability}\n"));
            }
        }
        if !self.decorations.is_empty() {
            let insert = lines
                .iter()
                .rposition(|line| {
                    let trimmed = line.trim_start();
                    trimmed.starts_with("OpDecorate ")
                        || trimmed.starts_with("OpDecorateId ")
                        || trimmed.starts_with("OpMemberDecorate ")
                        || trimmed.starts_with("OpMemberDecorateString ")
                        || trimmed.starts_with("OpGroupDecorate ")
                })
                .map_or_else(
                    || {
                        lines
                            .iter()
                            .position(|line| line.trim_start().starts_with("OpType"))
                            .unwrap_or(lines.len())
                    },
                    |index| index + 1,
                );
            for (offset, decoration) in self.decorations.iter().enumerate() {
                lines.insert(insert + offset, format!("{decoration}\n"));
            }
        }
        let mut output = lines.concat();
        if self.split_barrier_extension {
            output = output
                .replace("SplitBarrierINTEL", "SplitBarrierEXT")
                .replace("OpControlBarrierArriveINTEL", "OpControlBarrierArriveEXT")
                .replace("OpControlBarrierWaitINTEL", "OpControlBarrierWaitEXT");
        }
        if self.cooperative_matrix_maintenance1 {
            output = output
                .replace(
                    "CooperativeMatrixReductionsNV",
                    "CooperativeMatrixReductionsEXT",
                )
                .replace(
                    "CooperativeMatrixPerElementOperationsNV",
                    "CooperativeMatrixPerElementOperationsEXT",
                )
                .replace(
                    "OpCooperativeMatrixReduceNV",
                    "OpCooperativeMatrixReduceEXT",
                )
                .replace(
                    "OpCooperativeMatrixPerElementOpNV",
                    "OpCooperativeMatrixPerElementOpEXT",
                )
                .replace(
                    "OpCooperativeMatrixConvertNV",
                    "OpCooperativeMatrixConvertUseEXT",
                );
        }
        output
    }
}

pub fn scan_features(words: &[u32]) -> Result<Vec<String>> {
    let analysis = load_analysis_module(words)?;
    let types = TypeIndex::collect_preserved(&analysis.module, Some(&analysis.edits));
    Ok(collect_features(&analysis.module, &analysis.edits, &types))
}

fn collect_features(module: &Module, edits: &PreservedEdits, types: &TypeIndex) -> Vec<String> {
    let mut features = BTreeSet::new();
    if types.variables.values().any(|(pointer, storage)| {
        *storage == StorageClass::Uniform
            && types
                .pointee(*pointer)
                .and_then(|pointee| types.node(pointee))
                .is_some_and(|node| {
                    node.struct_members().iter().any(|member| {
                        matches!(types.node(*member), Some(TypeNode::RuntimeArray { .. }))
                    })
                })
    }) {
        features.insert("ShaderUniformBufferUnsizedArrayEXT");
    }
    let extensions: HashSet<&str> = module
        .extensions
        .iter()
        .filter_map(|instruction| match instruction.operands.as_slice() {
            [Operand::LiteralString(extension)] => Some(extension.as_str()),
            _ => None,
        })
        .collect();
    let split_extension = extensions.contains("SPV_EXT_split_barrier");
    let subgroup_partitioned_ext = extensions.contains("SPV_EXT_shader_subgroup_partitioned");
    let subgroup_partitioned_nv = extensions.contains("SPV_NV_shader_subgroup_partitioned");
    let cooperative_matrix_maintenance1 =
        extensions.contains("SPV_EXT_cooperative_matrix_maintenance1");
    let cooperative_matrix2 = extensions.contains("SPV_NV_cooperative_matrix2");
    let subgroup_partitioned_feature = || {
        if subgroup_partitioned_nv && !subgroup_partitioned_ext {
            "GroupNonUniformPartitionedNV"
        } else {
            "GroupNonUniformPartitionedEXT"
        }
    };
    for extension in &extensions {
        match *extension {
            "SPV_EXT_split_barrier" => {
                features.insert("SplitBarrierEXT");
            }
            "SPV_INTEL_split_barrier" => {
                features.insert("SplitBarrierINTEL");
            }
            "SPV_EXT_shader_subgroup_partitioned" => {
                features.insert("GroupNonUniformPartitionedEXT");
            }
            "SPV_NV_shader_subgroup_partitioned" => {
                features.insert("GroupNonUniformPartitionedNV");
            }
            "SPV_KHR_abort" => {
                features.insert("AbortKHR");
            }
            "SPV_KHR_constant_data" => {
                features.insert("ConstantDataKHR");
            }
            "SPV_KHR_bfloat16" => {
                features.insert("BFloat16TypeKHR");
            }
            "SPV_EXT_bfloat16_arithmetic" => {
                features.insert("BFloat16ArithmeticEXT");
            }
            "SPV_EXT_float8" => {
                features.insert("Float8EXT");
            }
            "SPV_EXT_replicated_composites" => {
                features.insert("ReplicatedCompositesEXT");
            }
            "SPV_KHR_fma" => {
                features.insert("FMAKHR");
            }
            "SPV_EXT_shader_64bit_indexing" => {
                features.insert("Shader64BitIndexingEXT");
            }
            "SPV_NV_raw_access_chains" => {
                features.insert("RawAccessChainsNV");
            }
            "SPV_EXT_long_vector" => {
                features.insert("LongVectorEXT");
            }
            "SPV_NV_push_constant_bank" => {
                features.insert("PushConstantBanksNV");
            }
            "SPV_ARM_cooperative_matrix_layouts" => {
                features.insert("CooperativeMatrixLayoutsARM");
            }
            "SPV_NV_cooperative_matrix_decode_vector" => {
                features.insert("CooperativeMatrixDecodeVectorNV");
            }
            "SPV_NV_tensor_addressing" => {
                features.insert("TensorAddressingNV");
            }
            "SPV_KHR_shader_clock" => {
                features.insert("ShaderClockKHR");
            }
            "SPV_KHR_untyped_pointers" => {
                features.insert("UntypedPointersKHR");
            }
            "SPV_EXT_shader_early_and_late_fragment_tests" => {
                features.insert("ShaderEarlyAndLateFragmentTestsEXT");
            }
            "SPV_AMD_shader_early_and_late_fragment_tests" => {
                features.insert("ShaderEarlyAndLateFragmentTestsAMD");
            }
            "SPV_EXT_cooperative_vector" => {
                features.insert("CooperativeVectorEXT");
            }
            "SPV_NV_cooperative_vector" => {
                features.insert("CooperativeVectorNV");
            }
            "SPV_QCOM_multiple_wait_queues" => {
                features.insert("MultipleWaitQueuesQCOM");
            }
            "SPV_QCOM_image_processing3" => {
                features.insert("ImageGatherLinearQCOM");
                features.insert("ImageGatherExtendedModesQCOM");
            }
            _ => {}
        }
    }
    if split_extension {
        features.remove("SplitBarrierINTEL");
    }
    for instruction in &module.capabilities {
        if let Some(Operand::Capability(capability)) = instruction.operands.first() {
            let value = *capability as u32;
            if value == rspirv::spirv::Capability::SplitBarrierINTEL as u32 {
                features.insert(if split_extension {
                    "SplitBarrierEXT"
                } else {
                    "SplitBarrierINTEL"
                });
            }
            if value == crate::raw::CAPABILITY_GROUP_NON_UNIFORM_PARTITIONED_EXT {
                features.insert(subgroup_partitioned_feature());
            }
            if let Some(name) = crate::raw::capability_feature(
                value,
                cooperative_matrix_maintenance1,
                cooperative_matrix2,
            ) {
                features.insert(name);
            }
            if value == crate::raw::CAPABILITY_DOT_PRODUCT_BFLOAT16_ACC_VALVE {
                features.insert("BFloat16TypeKHR");
            }
            if value == crate::raw::CAPABILITY_DOT_PRODUCT_FLOAT8_ACC_FLOAT32_VALVE {
                features.insert("Float8EXT");
            }
        }
    }
    for instruction in edits.capability_instructions() {
        if let Some(value) = instruction.get(1) {
            if *value == crate::raw::CAPABILITY_GROUP_NON_UNIFORM_PARTITIONED_EXT {
                features.insert(subgroup_partitioned_feature());
            }
            if let Some(name) = crate::raw::capability_feature(
                *value,
                cooperative_matrix_maintenance1,
                cooperative_matrix2,
            ) {
                features.insert(name);
            }
            if *value == crate::raw::CAPABILITY_DOT_PRODUCT_BFLOAT16_ACC_VALVE {
                features.insert("BFloat16TypeKHR");
            }
            if *value == crate::raw::CAPABILITY_DOT_PRODUCT_FLOAT8_ACC_FLOAT32_VALVE {
                features.insert("Float8EXT");
            }
        }
    }
    for instruction in edits.raw().instructions.values() {
        if let Some(name) = crate::raw::opcode_feature(instruction.opcode) {
            features.insert(name);
        }
    }
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if matches!(
                    instruction.class.opcode,
                    Op::ControlBarrierArriveINTEL | Op::ControlBarrierWaitINTEL
                ) {
                    features.insert(if split_extension {
                        "SplitBarrierEXT"
                    } else {
                        "SplitBarrierINTEL"
                    });
                }
                if matches!(instruction.class.opcode, Op::GroupNonUniformPartitionEXT) {
                    features.insert(subgroup_partitioned_feature());
                }
                if instruction.class.opcode == Op::ExecutionMode
                    && instruction.operands.iter().any(|operand| {
                        matches!(
                            operand,
                            Operand::ExecutionMode(
                                rspirv::spirv::ExecutionMode::EarlyAndLateFragmentTestsAMD
                            )
                        )
                    })
                {
                    features.insert("ShaderEarlyAndLateFragmentTestsAMD");
                }
                if instruction.class.opcode == Op::ExecutionMode
                    && instruction.operands.iter().any(|operand| {
                        matches!(
                            operand,
                            Operand::ExecutionMode(
                                rspirv::spirv::ExecutionMode::QuadDerivativesKHR
                                    | rspirv::spirv::ExecutionMode::RequireFullQuadsKHR
                            )
                        )
                    })
                {
                    features.insert("QuadControlKHR");
                }
            }
        }
    }
    for instruction in edits.execution_modes() {
        match instruction.get(2) {
            Some(5452) => {
                features.insert("ShaderEarlyAndLateFragmentTestsEXT");
            }
            Some(5088 | 5089) => {
                features.insert("QuadControlKHR");
            }
            Some(6031) => {
                features.insert("RayTracingOpacityMicromapExecutionModeKHR");
            }
            _ => {}
        }
    }
    features.into_iter().map(str::to_owned).collect()
}

fn collect_constant_data(
    edits: &PreservedEdits,
    types: &TypeIndex,
    names: &HashMap<u32, String>,
    constants: &ConstantIndex,
) -> Vec<ConstantData> {
    let mut utf8_types = HashSet::new();
    for instruction in edits.decoration_instructions() {
        let Some(&header) = instruction.first() else {
            continue;
        };
        let opcode = (header & 0xffff) as u16;
        if (opcode as u32 == Op::Decorate as u32 || opcode as u32 == Op::DecorateId as u32)
            && instruction.len() >= 3
            && instruction[2] == crate::raw::DECORATION_UTF_ENCODED_KHR
        {
            utf8_types.insert(instruction[1]);
        }
    }
    let mut entries = Vec::new();
    for instruction in edits.raw().instructions.values() {
        let specialization = match instruction.opcode {
            crate::raw::OP_CONSTANT_DATA_KHR => false,
            crate::raw::OP_SPEC_CONSTANT_DATA_KHR => true,
            _ => continue,
        };
        let words = &instruction.words;
        if words.len() < 3 {
            continue;
        }
        let (result_type, result_id) = (words[1], words[2]);
        let data = &words[3..];
        let (element_bits, declared) = match types.node(result_type) {
            Some(TypeNode::Array { element, length }) => {
                let bits = match types.node(*element) {
                    Some(TypeNode::Int { width, .. }) => *width,
                    _ => 0,
                };
                (bits, constants.u32(*length))
            }
            Some(TypeNode::RuntimeArray { element }) => {
                let bits = match types.node(*element) {
                    Some(TypeNode::Int { width, .. }) => *width,
                    _ => 0,
                };
                (bits, None)
            }
            _ => (0, None),
        };
        let elements = declared.unwrap_or_else(|| {
            (data.len() as u32 * 32)
                .checked_div(element_bits)
                .unwrap_or(0)
        });
        let utf8 = utf8_types.contains(&result_type);
        let text = if utf8 && element_bits == 8 && elements > 0 {
            let count = elements as usize;
            let mut bytes = Vec::with_capacity(count);
            for word in data {
                for byte in word.to_le_bytes() {
                    if bytes.len() >= count {
                        break;
                    }
                    bytes.push(byte);
                }
            }
            while bytes.last() == Some(&0) {
                bytes.pop();
            }
            Some(String::from_utf8_lossy(&bytes).into_owned())
        } else {
            None
        };
        entries.push(ConstantData {
            id: result_id,
            name: names.get(&result_id).cloned(),
            specialization,
            element_bits,
            elements,
            utf8,
            text,
        });
    }
    entries.sort_by_key(|entry| entry.id);
    entries
}

fn collect_names(module: &Module) -> (HashMap<u32, String>, HashMap<(u32, u32), String>) {
    let mut names = HashMap::new();
    let mut members = HashMap::new();
    for instruction in &module.debug_names {
        match instruction.class.opcode {
            Op::Name => {
                let [
                    rspirv::dr::Operand::IdRef(target),
                    rspirv::dr::Operand::LiteralString(name),
                ] = instruction.operands.as_slice()
                else {
                    continue;
                };
                names.insert(*target, name.clone());
            }
            Op::MemberName => {
                let [
                    rspirv::dr::Operand::IdRef(target),
                    rspirv::dr::Operand::LiteralBit32(member),
                    rspirv::dr::Operand::LiteralString(name),
                ] = instruction.operands.as_slice()
                else {
                    continue;
                };
                members.insert((*target, *member), name.clone());
            }
            _ => {}
        }
    }
    (names, members)
}

fn collect_local_sizes(module: &Module, constants: &ConstantIndex) -> HashMap<u32, [u32; 3]> {
    let mut literals = HashMap::new();
    let mut identifiers = HashMap::new();
    for instruction in &module.execution_modes {
        match instruction.operands.as_slice() {
            [
                rspirv::dr::Operand::IdRef(entry_point),
                rspirv::dr::Operand::ExecutionMode(ExecutionMode::LocalSize),
                rspirv::dr::Operand::LiteralBit32(x),
                rspirv::dr::Operand::LiteralBit32(y),
                rspirv::dr::Operand::LiteralBit32(z),
            ] => {
                literals.insert(*entry_point, [*x, *y, *z]);
            }
            [
                rspirv::dr::Operand::IdRef(entry_point),
                rspirv::dr::Operand::ExecutionMode(ExecutionMode::LocalSizeId),
                rest @ ..,
            ] => {
                let ids: Vec<u32> = rest.iter().filter_map(id_ref).collect();
                if ids.len() == 3
                    && let (Some(x), Some(y), Some(z)) = (
                        constants.u32(ids[0]),
                        constants.u32(ids[1]),
                        constants.u32(ids[2]),
                    )
                {
                    identifiers.insert(*entry_point, [x, y, z]);
                }
            }
            _ => {}
        }
    }
    literals.extend(identifiers);
    literals
}

fn collect_entry_points(module: &Module, local_sizes: &HashMap<u32, [u32; 3]>) -> Vec<EntryPoint> {
    module
        .entry_points
        .iter()
        .filter_map(|instruction| {
            let [
                rspirv::dr::Operand::ExecutionModel(model),
                rspirv::dr::Operand::IdRef(entry_point),
                rspirv::dr::Operand::LiteralString(name),
                rest @ ..,
            ] = instruction.operands.as_slice()
            else {
                return None;
            };
            Some(EntryPoint {
                name: name.clone(),
                stage: ShaderStage::from_execution_model(*model),
                workgroup_size: local_sizes.get(entry_point).copied().unwrap_or_default(),
                interface: rest.iter().filter_map(id_ref).collect(),
            })
        })
        .collect()
}

fn collect_bindings(
    module: &Module,
    types: &TypeIndex,
    names: &HashMap<u32, String>,
    member_names: &HashMap<(u32, u32), String>,
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
) -> Result<Vec<Binding>> {
    let comparison_samplers = collect_comparison_samplers(module, types);
    let commutative_atomics = collect_commutative_atomics(module, types);
    let mut solver = LayoutSolver::new(types, decorations, constants);
    let mut layout = LayoutBuilder::new(types, names, member_names, decorations, constants);
    let mut bindings = Vec::new();
    let mut seen = HashSet::new();
    for (variable, storage, pointee) in sorted_variables(types) {
        if !seen.insert(variable) {
            continue;
        }
        if let Some(mut binding) = variable_binding(
            variable,
            pointee,
            storage,
            types,
            names,
            decorations,
            &comparison_samplers,
            constants,
            &mut solver,
        )? {
            if binding.kind.buffered()
                && let Some(pointee) = pointee
            {
                binding.layout = layout.binding_layout(pointee, &binding.name);
            }
            if commutative_atomics.contains(&variable) {
                binding.write_mode = WriteMode::AtomicCommutative;
            }
            bindings.push(binding);
        }
    }
    bindings.sort_by_key(|binding| (binding.group, binding.binding, binding.variable));
    Ok(bindings)
}

fn sorted_variables(types: &TypeIndex) -> Vec<(u32, StorageClass, Option<u32>)> {
    let mut variables: Vec<(u32, StorageClass, Option<u32>)> = types
        .variables
        .iter()
        .map(|(id, (pointer_type, storage))| (*id, *storage, types.pointee(*pointer_type)))
        .chain(
            types
                .untyped_variables
                .iter()
                .map(|(id, entry)| (*id, entry.storage, entry.data_type)),
        )
        .collect();
    variables.sort_by_key(|(id, _, _)| *id);
    variables
}

#[derive(Clone, Copy)]
enum Root {
    Global(u32),
    Local(u32),
}

fn collect_commutative_atomics(module: &Module, types: &TypeIndex) -> HashSet<u32> {
    let storage: HashSet<u32> = types
        .variables
        .iter()
        .filter(|(_, (_, class))| matches!(class, StorageClass::StorageBuffer))
        .map(|(id, _)| *id)
        .chain(
            types
                .untyped_variables
                .iter()
                .filter(|(_, entry)| matches!(entry.storage, StorageClass::StorageBuffer))
                .map(|(id, _)| *id),
        )
        .collect();
    if storage.is_empty() {
        return HashSet::new();
    }
    let mut has_call = false;
    let mut has_pointer_merge = false;
    let mut local_vars: HashSet<u32> = HashSet::new();
    let mut chains: HashMap<u32, u32> = HashMap::new();
    let mut inspect = |instruction: &Instruction| match instruction.class.opcode {
        Op::FunctionCall => has_call = true,
        Op::Phi | Op::Select => {
            if let Some(result_type) = instruction.result_type
                && matches!(
                    types.node(result_type),
                    Some(TypeNode::Pointer {
                        storage: StorageClass::StorageBuffer,
                        ..
                    })
                )
            {
                has_pointer_merge = true;
            }
        }
        Op::Variable => {
            if let (Some(result_id), Some(Operand::StorageClass(StorageClass::Function))) =
                (instruction.result_id, instruction.operands.first())
            {
                local_vars.insert(result_id);
            }
        }
        Op::AccessChain
        | Op::InBoundsAccessChain
        | Op::PtrAccessChain
        | Op::InBoundsPtrAccessChain
        | Op::UntypedAccessChainKHR
        | Op::UntypedInBoundsAccessChainKHR
        | Op::UntypedPtrAccessChainKHR
        | Op::UntypedInBoundsPtrAccessChainKHR
        | Op::RawAccessChainNV
        | Op::CopyObject
        | Op::Bitcast => {
            let untyped = matches!(
                instruction.class.opcode,
                Op::UntypedAccessChainKHR
                    | Op::UntypedInBoundsAccessChainKHR
                    | Op::UntypedPtrAccessChainKHR
                    | Op::UntypedInBoundsPtrAccessChainKHR
            );
            let base_index = usize::from(untyped);
            if let Some(result_id) = instruction.result_id
                && let Some(base) = instruction.operands.get(base_index).and_then(id_ref)
                && (instruction.class.opcode != Op::Bitcast
                    || instruction
                        .result_type
                        .is_some_and(|result_type| types.pointer_storage(result_type).is_some()))
            {
                chains.insert(result_id, base);
            }
        }
        _ => {}
    };
    for instruction in &module.types_global_values {
        inspect(instruction);
    }
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                inspect(instruction);
            }
        }
    }
    if has_call || has_pointer_merge {
        return HashSet::new();
    }
    let root_of = |mut id: u32| -> Option<Root> {
        for _ in 0..64 {
            if storage.contains(&id) {
                return Some(Root::Global(id));
            }
            if local_vars.contains(&id) {
                return Some(Root::Local(id));
            }
            id = *chains.get(&id)?;
        }
        None
    };
    let mut tainted_locals: HashSet<u32> = HashSet::new();
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if instruction.class.opcode == Op::Variable {
                    continue;
                }
                for (index, operand) in instruction.operands.iter().enumerate() {
                    if let Some(id) = id_ref(operand)
                        && local_vars.contains(&id)
                        && !(instruction.class.opcode == Op::Store && index == 0)
                    {
                        tainted_locals.insert(id);
                    }
                }
            }
        }
    }
    let mut general: HashSet<u32> = HashSet::new();
    let mut results: HashMap<u32, u32> = HashMap::new();
    let mut atomic_counts: HashMap<u32, usize> = HashMap::new();
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if instruction.class.opcode == Op::Variable {
                    continue;
                }
                let mut roots: Vec<(usize, u32)> = Vec::new();
                for (index, operand) in instruction.operands.iter().enumerate() {
                    if let Some(id) = id_ref(operand)
                        && let Some(Root::Global(variable)) = root_of(id)
                    {
                        roots.push((index, variable));
                    }
                }
                if roots.is_empty() {
                    continue;
                }
                let opcode = instruction.class.opcode;
                match opcode {
                    Op::AccessChain
                    | Op::InBoundsAccessChain
                    | Op::PtrAccessChain
                    | Op::InBoundsPtrAccessChain
                    | Op::UntypedAccessChainKHR
                    | Op::UntypedInBoundsAccessChainKHR
                    | Op::UntypedPtrAccessChainKHR
                    | Op::UntypedInBoundsPtrAccessChainKHR
                    | Op::RawAccessChainNV
                    | Op::CopyObject
                    | Op::Bitcast => {
                        let base_index = usize::from(matches!(
                            opcode,
                            Op::UntypedAccessChainKHR
                                | Op::UntypedInBoundsAccessChainKHR
                                | Op::UntypedPtrAccessChainKHR
                                | Op::UntypedInBoundsPtrAccessChainKHR
                        ));
                        for (index, variable) in roots {
                            if index != base_index {
                                general.insert(variable);
                            }
                        }
                    }
                    Op::Load | Op::ArrayLength | Op::AtomicLoad => {
                        for (_, variable) in roots {
                            general.insert(variable);
                        }
                    }
                    Op::Store | Op::CopyMemory | Op::CopyMemorySized => {
                        for (_, variable) in roots {
                            general.insert(variable);
                        }
                    }
                    opcode if cooperative::is_accumulate(opcode) => {
                        for (index, variable) in roots {
                            if index == 0 {
                                *atomic_counts.entry(variable).or_default() += 1;
                            } else {
                                general.insert(variable);
                            }
                        }
                    }
                    opcode if commutative_atomic(opcode) => {
                        for (index, variable) in roots {
                            if index == 0
                                && let Some(result_id) = instruction.result_id
                            {
                                results.insert(result_id, variable);
                                *atomic_counts.entry(variable).or_default() += 1;
                            } else {
                                general.insert(variable);
                            }
                        }
                    }
                    opcode if atomic_write(opcode) => {
                        for (_, variable) in roots {
                            general.insert(variable);
                        }
                    }
                    _ => {
                        for (_, variable) in roots {
                            general.insert(variable);
                        }
                    }
                }
            }
        }
    }
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                for (index, operand) in instruction.operands.iter().enumerate() {
                    let Some(id) = id_ref(operand) else {
                        continue;
                    };
                    let Some(&variable) = results.get(&id) else {
                        continue;
                    };
                    let safe = instruction.class.opcode == Op::Store
                        && index == 1
                        && instruction
                            .operands
                            .first()
                            .and_then(id_ref)
                            .and_then(root_of)
                            .is_some_and(|root| match root {
                                Root::Local(local) => !tainted_locals.contains(&local),
                                Root::Global(_) => false,
                            });
                    if !safe {
                        general.insert(variable);
                    }
                }
            }
        }
    }
    atomic_counts
        .into_keys()
        .filter(|variable| !general.contains(variable))
        .collect()
}

fn atomic_write(opcode: Op) -> bool {
    matches!(
        opcode,
        Op::AtomicStore
            | Op::AtomicExchange
            | Op::AtomicCompareExchange
            | Op::AtomicCompareExchangeWeak
            | Op::AtomicIDecrement
            | Op::AtomicISub
    )
}

fn collect_comparison_samplers(module: &Module, types: &TypeIndex) -> HashSet<u32> {
    let conducts_sampler = types
        .variables
        .values()
        .filter_map(|(pointer_type, _)| types.pointee(*pointer_type))
        .chain(
            types
                .untyped_variables
                .values()
                .filter_map(|entry| entry.data_type),
        )
        .any(|pointee| {
            matches!(
                peel_array(types, pointee).and_then(|peeled| types.node(peeled)),
                Some(TypeNode::Sampler) | Some(TypeNode::SampledImage { .. })
            )
        });
    if !conducts_sampler {
        return HashSet::new();
    }
    let mut loads = HashMap::new();
    let mut images = Vec::new();
    let mut samplers = HashSet::new();
    for instruction in module.all_inst_iter() {
        match instruction.class.opcode {
            Op::Load => {
                let (Some(result_id), [rspirv::dr::Operand::IdRef(pointer), ..]) =
                    (instruction.result_id, instruction.operands.as_slice())
                else {
                    continue;
                };
                loads.insert(result_id, *pointer);
            }
            Op::SampledImage => {
                let (
                    Some(result_type),
                    [
                        rspirv::dr::Operand::IdRef(_),
                        rspirv::dr::Operand::IdRef(sampler),
                    ],
                ) = (instruction.result_type, instruction.operands.as_slice())
                else {
                    continue;
                };
                images.push((result_type, *sampler));
            }
            _ => {}
        }
    }
    for (result_type, sampler) in images {
        let Some(TypeNode::SampledImage { image }) = types.node(result_type) else {
            continue;
        };
        let Some(TypeNode::Image { depth, .. }) = types.node(*image) else {
            continue;
        };
        if *depth == 0 {
            continue;
        }
        if let Some(pointer) = loads.get(&sampler) {
            samplers.insert(*pointer);
        }
    }
    samplers
}

fn variable_binding(
    variable: u32,
    pointer: Option<u32>,
    storage: StorageClass,
    types: &TypeIndex,
    names: &HashMap<u32, String>,
    decorations: &DecorationIndex,
    comparison_samplers: &HashSet<u32>,
    constants: &ConstantIndex,
    solver: &mut LayoutSolver<'_>,
) -> Result<Option<Binding>> {
    let (Some(group), Some(binding)) = (
        decorations.lit(variable, Decoration::DescriptorSet),
        decorations.lit(variable, Decoration::Binding),
    ) else {
        return Ok(None);
    };
    let layout_type = layout_type_of(types, pointer);
    let array = array_shape(types, pointer, constants);
    let (kind, image_format) = match storage {
        StorageClass::Uniform => {
            if layout_type.is_some_and(|ty| decorations.has(ty, Decoration::BufferBlock)) {
                (
                    BindingKind::StorageBuffer {
                        read_only: is_read_only(decorations, types, variable, layout_type),
                    },
                    None,
                )
            } else {
                (BindingKind::UniformBuffer, None)
            }
        }
        StorageClass::StorageBuffer => (
            BindingKind::StorageBuffer {
                read_only: is_read_only(decorations, types, variable, layout_type),
            },
            None,
        ),
        StorageClass::UniformConstant => {
            match uniform_constant_kind(types, pointer, variable, comparison_samplers, decorations)
            {
                Some(kind) => kind,
                None => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    let buffer_size = match layout_type {
        Some(layout_type) if kind.buffered() => solver.size(layout_type),
        _ => None,
    };
    Ok(Some(Binding {
        group,
        binding,
        kind,
        array,
        variable,
        name: names.get(&variable).cloned().unwrap_or_default(),
        buffer_size,
        layout: None,
        write_mode: WriteMode::General,
        image_format,
    }))
}

fn array_shape(types: &TypeIndex, pointee: Option<u32>, constants: &ConstantIndex) -> ArrayShape {
    match pointee.and_then(|type_id| types.node(type_id)) {
        Some(TypeNode::Array { length, .. }) => match constants.u32(*length) {
            Some(length) => ArrayShape::Fixed(length),
            None => ArrayShape::Runtime,
        },
        Some(TypeNode::RuntimeArray { .. }) => ArrayShape::Runtime,
        _ => ArrayShape::Scalar,
    }
}

fn layout_type_of(types: &TypeIndex, pointee: Option<u32>) -> Option<u32> {
    peel_array(types, pointee?)
}

fn uniform_constant_kind(
    types: &TypeIndex,
    pointee: Option<u32>,
    variable: u32,
    comparison_samplers: &HashSet<u32>,
    decorations: &DecorationIndex,
) -> Option<(BindingKind, Option<u32>)> {
    let pointee = peel_array(types, pointee?)?;
    match types.node(pointee)? {
        TypeNode::Image {
            dim,
            sampled,
            depth,
            arrayed,
            multisampled,
            format,
        } => Some(if *dim == Dim::DimSubpassData {
            (BindingKind::InputAttachment, None)
        } else {
            let kind = image_kind(
                *sampled,
                *depth,
                *arrayed,
                *multisampled,
                false,
                decorations.has(variable, Decoration::NonWritable),
            );
            let image_format = matches!(kind, BindingKind::StorageImage { .. })
                .then_some(*format)
                .filter(|format| *format != 0);
            (kind, image_format)
        }),
        TypeNode::SampledImage { image } => match types.node(peel_array(types, *image)?)? {
            TypeNode::Image {
                dim,
                sampled,
                depth,
                arrayed,
                multisampled,
                ..
            } => Some(if *dim == Dim::DimSubpassData {
                (BindingKind::InputAttachment, None)
            } else {
                (
                    image_kind(
                        *sampled,
                        *depth,
                        *arrayed,
                        *multisampled,
                        true,
                        decorations.has(variable, Decoration::NonWritable),
                    ),
                    None,
                )
            }),
            _ => None,
        },
        TypeNode::Sampler => Some((
            BindingKind::Sampler {
                comparison: comparison_samplers.contains(&variable),
            },
            None,
        )),
        TypeNode::AccelerationStructure => Some((BindingKind::AccelerationStructure, None)),
        TypeNode::TensorArm { .. } => Some((
            BindingKind::Tensor {
                read_only: decorations.has(variable, Decoration::NonWritable),
            },
            None,
        )),
        _ => None,
    }
}

fn image_kind(
    sampled: u32,
    depth: u32,
    arrayed: bool,
    multisampled: bool,
    combined: bool,
    read_only: bool,
) -> BindingKind {
    if sampled == 2 {
        return BindingKind::StorageImage { read_only };
    }
    BindingKind::SampledImage {
        depth: depth == 1 || depth == 2,
        arrayed,
        multisampled,
        combined,
    }
}

fn is_read_only(
    decorations: &DecorationIndex,
    types: &TypeIndex,
    variable: u32,
    layout_type: Option<u32>,
) -> bool {
    if decorations.has(variable, Decoration::NonWritable) {
        return true;
    }
    let Some(layout_type) = layout_type else {
        return false;
    };
    if decorations.has(layout_type, Decoration::NonWritable) {
        return true;
    }
    let Some(TypeNode::Struct { members }) = types.node(layout_type) else {
        return false;
    };
    !members.is_empty()
        && members.iter().enumerate().all(|(index, _)| {
            decorations.member_has(layout_type, index as u32, Decoration::NonWritable)
        })
}

fn array_stride(
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
    type_id: u32,
) -> Option<u32> {
    decorations
        .lit(type_id, Decoration::ArrayStride)
        .or_else(|| {
            decorations
                .id_lit(type_id, Decoration::ArrayStrideIdEXT)
                .and_then(|id| constants.u32(id))
        })
}

fn member_offset(
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
    structure: u32,
    member: u32,
) -> Option<u32> {
    decorations
        .member_lit(structure, member, Decoration::Offset)
        .or_else(|| {
            decorations
                .member_id_lit(structure, member, Decoration::OffsetIdEXT)
                .and_then(|id| constants.u32(id))
        })
}

struct LayoutSolver<'a> {
    types: &'a TypeIndex,
    decorations: &'a DecorationIndex,
    constants: &'a ConstantIndex,
    visiting: HashSet<u32>,
    depth: u32,
}

impl<'a> LayoutSolver<'a> {
    fn new(
        types: &'a TypeIndex,
        decorations: &'a DecorationIndex,
        constants: &'a ConstantIndex,
    ) -> Self {
        Self {
            types,
            decorations,
            constants,
            visiting: HashSet::new(),
            depth: 0,
        }
    }

    fn descend(&mut self, type_id: u32) -> Option<()> {
        if self.depth >= MAX_TYPE_DEPTH || !self.visiting.insert(type_id) {
            return None;
        }
        self.depth += 1;
        Some(())
    }

    fn ascend(&mut self, type_id: u32) {
        self.visiting.remove(&type_id);
        self.depth -= 1;
    }

    fn size(&mut self, type_id: u32) -> Option<u32> {
        self.descend(type_id)?;
        let result = self.size_of(type_id);
        self.ascend(type_id);
        result
    }

    fn size_of(&mut self, type_id: u32) -> Option<u32> {
        match self.types.node(type_id)?.clone() {
            TypeNode::Int { .. } | TypeNode::Float { .. } => self.scalar_bytes(type_id),
            TypeNode::Vector { component, count } if (2..=4).contains(&count) => {
                let bits = self.scalar_bits(component)?.checked_mul(count)?;
                Some(bits.div_ceil(8))
            }
            TypeNode::Matrix { column, count } => {
                let column_size = self.size(column)?;
                let column_alignment = self.alignment(column)?;
                round_up(column_size, column_alignment)?.checked_mul(count)
            }
            TypeNode::Array { element, length } => {
                let length = self.constants.u32(length)?;
                if length == 0 {
                    return Some(0);
                }
                let element_size = self.size(element)?;
                let declared_stride = array_stride(self.decorations, self.constants, type_id);
                let stride = match declared_stride {
                    Some(stride) => stride,
                    None => round_up(element_size, self.alignment(element)?)?,
                };
                length
                    .checked_sub(1)?
                    .checked_mul(stride)?
                    .checked_add(element_size)
            }
            TypeNode::Struct { members } => {
                let mut end = 0;
                let mut alignment = 1;
                for (index, member) in members.iter().enumerate() {
                    let member_alignment = self.alignment(*member)?;
                    let offset = match member_offset(
                        self.decorations,
                        self.constants,
                        type_id,
                        index as u32,
                    ) {
                        Some(offset) => offset,
                        None => round_up(end, member_alignment)?,
                    };
                    let member_size = self.size(*member)?;
                    end = end.max(offset.checked_add(member_size)?);
                    alignment = alignment.max(member_alignment);
                }
                round_up(end, alignment)
            }
            TypeNode::Pointer { .. } => Some(8),
            TypeNode::RuntimeArray { .. } => Some(0),
            TypeNode::Image { .. }
            | TypeNode::Sampler
            | TypeNode::SampledImage { .. }
            | TypeNode::AccelerationStructure
            | TypeNode::CooperativeMatrix { .. }
            | TypeNode::CooperativeVector { .. }
            | TypeNode::CooperativeVectorMatrix { .. }
            | TypeNode::TensorArm { .. } => None,
            TypeNode::Bool => Some(4),
            TypeNode::Vector { .. } | TypeNode::Void | TypeNode::Other => None,
        }
    }

    fn alignment(&mut self, type_id: u32) -> Option<u32> {
        self.descend(type_id)?;
        let result = self.alignment_of(type_id);
        self.ascend(type_id);
        result
    }

    fn alignment_of(&mut self, type_id: u32) -> Option<u32> {
        match self.types.node(type_id)?.clone() {
            TypeNode::Int { .. } | TypeNode::Float { .. } => self.scalar_bytes(type_id),
            TypeNode::Vector { component, count } if (2..=4).contains(&count) => {
                if self
                    .scalar_bits(component)
                    .is_some_and(|bits| !bits.is_multiple_of(8))
                {
                    Some(1)
                } else {
                    self.scalar_bytes(component)?
                        .checked_mul(count.checked_next_power_of_two()?)
                }
            }
            TypeNode::Matrix { column, .. } => self.alignment(column),
            TypeNode::Array { element, .. } => self.alignment(element),
            TypeNode::Struct { members } => {
                let mut alignment = 1u32;
                for member in members {
                    alignment = alignment.max(self.alignment(member)?);
                }
                Some(alignment)
            }
            TypeNode::Pointer { .. } => Some(8),
            TypeNode::Bool => Some(4),
            TypeNode::RuntimeArray { element } => self.alignment(element),
            TypeNode::Image { .. }
            | TypeNode::Sampler
            | TypeNode::SampledImage { .. }
            | TypeNode::AccelerationStructure
            | TypeNode::CooperativeMatrix { .. }
            | TypeNode::CooperativeVector { .. }
            | TypeNode::CooperativeVectorMatrix { .. }
            | TypeNode::TensorArm { .. }
            | TypeNode::Vector { .. }
            | TypeNode::Void
            | TypeNode::Other => None,
        }
    }

    fn scalar_bits(&self, type_id: u32) -> Option<u32> {
        match self.types.node(type_id)? {
            TypeNode::Int { width, .. } if matches!(*width, 8 | 16 | 32 | 64) => Some(*width),
            TypeNode::Float { width, encoding } => {
                layout_float_scalar(*width, *encoding).map(ScalarType::bits)
            }
            _ => None,
        }
    }

    fn scalar_bytes(&self, type_id: u32) -> Option<u32> {
        self.scalar_bits(type_id).map(|bits| bits.div_ceil(8))
    }
}

fn collect_push_constant_blocks(
    types: &TypeIndex,
    names: &HashMap<u32, String>,
    member_names: &HashMap<(u32, u32), String>,
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
) -> Vec<PushConstantBlock> {
    let mut builder = LayoutBuilder::new(types, names, member_names, decorations, constants);
    let mut blocks = Vec::new();
    for (variable, storage, pointer) in sorted_variables(types) {
        if storage != StorageClass::PushConstant {
            continue;
        }
        let name = names.get(&variable).cloned().unwrap_or_default();
        let layout = pointer.and_then(|pointee| {
            let mut layout = builder.build(pointee, MatrixDecor::default())?;
            if let LayoutType::Struct {
                name: struct_name, ..
            } = &mut layout
                && struct_name.is_empty()
            {
                *struct_name = name.clone();
            }
            Some(layout)
        });
        blocks.push(PushConstantBlock {
            variable,
            name,
            bank: decorations.lit(variable, Decoration::BankNV).unwrap_or(0),
            member_offset: decorations
                .lit(variable, Decoration::MemberOffsetNV)
                .unwrap_or(0),
            layout,
        });
    }
    blocks
}

#[derive(Clone, Copy, Default)]
struct MatrixDecor {
    stride: Option<u32>,
    row_major: Option<bool>,
}

pub(crate) struct LayoutBuilder<'a> {
    types: &'a TypeIndex,
    names: &'a HashMap<u32, String>,
    member_names: &'a HashMap<(u32, u32), String>,
    decorations: &'a DecorationIndex,
    constants: &'a ConstantIndex,
    visiting: HashSet<u32>,
    depth: u32,
}

impl<'a> LayoutBuilder<'a> {
    pub(crate) fn new(
        types: &'a TypeIndex,
        names: &'a HashMap<u32, String>,
        member_names: &'a HashMap<(u32, u32), String>,
        decorations: &'a DecorationIndex,
        constants: &'a ConstantIndex,
    ) -> Self {
        Self {
            types,
            names,
            member_names,
            decorations,
            constants,
            visiting: HashSet::new(),
            depth: 0,
        }
    }

    pub(crate) fn binding_layout(
        &mut self,
        pointee: u32,
        fallback_name: &str,
    ) -> Option<LayoutType> {
        let block_type = peel_array(self.types, pointee)?;
        let mut layout = self.build(block_type, MatrixDecor::default())?;
        if let LayoutType::Struct {
            name: struct_name, ..
        } = &mut layout
            && struct_name.is_empty()
        {
            *struct_name = fallback_name.to_owned();
        }
        Some(layout)
    }

    fn scalar(&self, type_id: u32) -> Option<ScalarType> {
        match self.types.node(type_id)? {
            TypeNode::Bool => Some(ScalarType {
                kind: ScalarKind::Bool,
                width: 32,
            }),
            TypeNode::Int { width, signed } if matches!(*width, 8 | 16 | 32 | 64) => {
                Some(ScalarType {
                    kind: if *signed {
                        ScalarKind::SignedInt
                    } else {
                        ScalarKind::UnsignedInt
                    },
                    width: *width,
                })
            }
            TypeNode::Float { width, encoding } => layout_float_scalar(*width, *encoding)
                .map(|_| ScalarType::from_float(*encoding, *width)),
            _ => None,
        }
    }

    fn build(&mut self, type_id: u32, matrix: MatrixDecor) -> Option<LayoutType> {
        if self.depth >= MAX_TYPE_DEPTH || !self.visiting.insert(type_id) {
            return None;
        }
        self.depth += 1;
        let result = self.build_inner(type_id, matrix);
        self.depth -= 1;
        self.visiting.remove(&type_id);
        result
    }

    fn build_inner(&mut self, type_id: u32, matrix: MatrixDecor) -> Option<LayoutType> {
        if let Some(scalar) = self.scalar(type_id) {
            return Some(LayoutType::Scalar(scalar));
        }
        match self.types.node(type_id)?.clone() {
            TypeNode::Vector { component, count } if (2..=4).contains(&count) => {
                Some(LayoutType::Vector {
                    scalar: self.scalar(component)?,
                    count,
                })
            }
            TypeNode::Matrix { column, count } if (2..=4).contains(&count) => {
                let TypeNode::Vector {
                    component,
                    count: rows,
                } = self.types.node(column)?.clone()
                else {
                    return None;
                };
                if !(2..=4).contains(&rows) {
                    return None;
                }
                let scalar = self.scalar(component)?;
                let row_major = matrix.row_major.unwrap_or(false);
                let vector_count = if row_major { count } else { rows };
                let stride = matrix.stride.unwrap_or(
                    scalar
                        .bits()
                        .checked_mul(vector_count)
                        .map(|bits| bits.div_ceil(8))?,
                );
                Some(LayoutType::Matrix {
                    scalar,
                    rows,
                    columns: count,
                    stride,
                    row_major,
                })
            }
            TypeNode::Pointer { .. } => Some(LayoutType::Scalar(ScalarType {
                kind: ScalarKind::UnsignedInt,
                width: 64,
            })),
            TypeNode::Array { element, length } => {
                let element_layout = self.build(element, matrix)?;
                let stride = array_stride(self.decorations, self.constants, type_id)
                    .or_else(|| round_up(element_layout.size(), element_layout.align()))?;
                let length = self.constants.u32(length);
                Some(LayoutType::Array {
                    element: Box::new(element_layout),
                    length,
                    stride,
                })
            }
            TypeNode::RuntimeArray { element } => {
                let element_layout = self.build(element, matrix)?;
                let stride = array_stride(self.decorations, self.constants, type_id)
                    .or_else(|| round_up(element_layout.size(), element_layout.align()))?;
                Some(LayoutType::Array {
                    element: Box::new(element_layout),
                    length: None,
                    stride,
                })
            }
            TypeNode::Struct { members } => {
                let mut layout_members = Vec::with_capacity(members.len());
                let mut cursor = 0u32;
                let mut alignment = 1u32;
                for (index, member_type) in members.iter().enumerate() {
                    let member_index = index as u32;
                    let member_matrix = MatrixDecor {
                        stride: self.decorations.member_lit(
                            type_id,
                            member_index,
                            Decoration::MatrixStride,
                        ),
                        row_major: if self.decorations.member_has(
                            type_id,
                            member_index,
                            Decoration::RowMajor,
                        ) {
                            Some(true)
                        } else if self.decorations.member_has(
                            type_id,
                            member_index,
                            Decoration::ColMajor,
                        ) {
                            Some(false)
                        } else {
                            None
                        },
                    };
                    let ty = self.build(*member_type, member_matrix)?;
                    let offset = match member_offset(
                        self.decorations,
                        self.constants,
                        type_id,
                        member_index,
                    ) {
                        Some(offset) => offset,
                        None => round_up(cursor, ty.align())?,
                    };
                    cursor = cursor.max(offset.checked_add(ty.size())?);
                    alignment = alignment.max(ty.align());
                    let name = self
                        .member_names
                        .get(&(type_id, member_index))
                        .cloned()
                        .unwrap_or_else(|| format!("member{member_index}"));
                    layout_members.push(LayoutMember {
                        name,
                        offset,
                        ty,
                        origin: crate::layout::LayoutOrigin::Declared,
                    });
                }
                let size = if layout_members.is_empty() {
                    0
                } else if layout_members
                    .iter()
                    .any(|member| member.ty.has_runtime_array())
                {
                    cursor
                } else {
                    round_up(cursor, alignment)?
                };
                let name = self.names.get(&type_id).cloned().unwrap_or_default();
                Some(LayoutType::Struct {
                    name,
                    members: layout_members,
                    size,
                })
            }
            _ => None,
        }
    }
}

fn collect_push_constant_bytes(
    module: &Module,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
) -> Result<u32> {
    let mut solver = LayoutSolver::new(types, decorations, constants);
    let mut end_offset = 0;
    for (variable, storage, pointer) in sorted_variables(types) {
        if storage != StorageClass::PushConstant {
            continue;
        }
        let Some(pointee) = pointer else {
            continue;
        };
        let size = solver
            .size(pointee)
            .ok_or(Error::UnsupportedLayout { type_id: pointee })?;
        let base = decorations
            .lit(variable, Decoration::MemberOffsetNV)
            .unwrap_or(0);
        end_offset = end_offset.max(base.saturating_add(size));
    }
    let _ = module;
    Ok(end_offset)
}

fn round_up(value: u32, alignment: u32) -> Option<u32> {
    if alignment == 0 {
        return None;
    }
    value.div_ceil(alignment).checked_mul(alignment)
}
