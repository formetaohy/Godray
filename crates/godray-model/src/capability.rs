use godray_core::GraphicsApi;

pub const CODE_REPLAY_DEGRADED: &str = "replay-capability-degraded";
pub const CODE_REPLAY_RISK: &str = "replay-capability-risk";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapabilitySeverity {
    Info,
    Warning,
    Error,
}

impl CapabilitySeverity {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapabilityRequirement {
    Required,
    Degradable,
}

impl CapabilityRequirement {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Degradable => "degradable",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapabilityAction {
    ClearFeature,
    SkipQueries,
    LowerShader,
    ClampViewLevels,
    RequireSupport,
}

impl CapabilityAction {
    pub const fn name(self) -> &'static str {
        match self {
            Self::ClearFeature => "clear-feature",
            Self::SkipQueries => "skip-queries",
            Self::LowerShader => "lower-shader",
            Self::ClampViewLevels => "clamp-view-levels",
            Self::RequireSupport => "require-support",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CapabilityDiagnostic {
    pub api: GraphicsApi,
    pub code: &'static str,
    pub capability: &'static str,
    pub subject: String,
    pub requirement: CapabilityRequirement,
    pub action: CapabilityAction,
    pub severity: CapabilitySeverity,
    pub message: String,
}

impl CapabilityDiagnostic {
    pub fn degraded(
        api: GraphicsApi,
        capability: &'static str,
        subject: impl Into<String>,
        action: CapabilityAction,
        message: impl Into<String>,
    ) -> Self {
        Self {
            api,
            code: CODE_REPLAY_DEGRADED,
            capability,
            subject: subject.into(),
            requirement: CapabilityRequirement::Degradable,
            action,
            severity: CapabilitySeverity::Warning,
            message: message.into(),
        }
    }

    pub fn risk(
        api: GraphicsApi,
        capability: &'static str,
        subject: impl Into<String>,
        action: CapabilityAction,
        message: impl Into<String>,
    ) -> Self {
        Self {
            api,
            code: CODE_REPLAY_RISK,
            capability,
            subject: subject.into(),
            requirement: CapabilityRequirement::Degradable,
            action,
            severity: CapabilitySeverity::Info,
            message: message.into(),
        }
    }
}

pub const CODE_REPLAY_REQUIRED: &str = "replay-capability-required";

impl CapabilityDiagnostic {
    pub fn required(
        api: GraphicsApi,
        capability: &'static str,
        subject: impl Into<String>,
        action: CapabilityAction,
        message: impl Into<String>,
    ) -> Self {
        Self {
            api,
            code: CODE_REPLAY_REQUIRED,
            capability,
            subject: subject.into(),
            requirement: CapabilityRequirement::Required,
            action,
            severity: CapabilitySeverity::Error,
            message: message.into(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CapabilityNegotiation {
    diagnostics: Vec<CapabilityDiagnostic>,
    failures: Vec<String>,
}

impl CapabilityNegotiation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn require(
        &mut self,
        api: GraphicsApi,
        capability: &'static str,
        subject: impl Into<String>,
        action: CapabilityAction,
        available: bool,
        message: impl Into<String>,
    ) -> bool {
        if available {
            return true;
        }
        let message = message.into();
        self.failures.push(message.clone());
        self.diagnostics.push(CapabilityDiagnostic::required(
            api, capability, subject, action, message,
        ));
        false
    }

    pub fn degrade(
        &mut self,
        api: GraphicsApi,
        capability: &'static str,
        subject: impl Into<String>,
        action: CapabilityAction,
        available: bool,
        message: impl Into<String>,
    ) -> bool {
        if available {
            return true;
        }
        self.diagnostics.push(CapabilityDiagnostic::degraded(
            api, capability, subject, action, message,
        ));
        false
    }

    pub fn diagnostics(&self) -> &[CapabilityDiagnostic] {
        &self.diagnostics
    }

    pub fn into_diagnostics(self) -> Vec<CapabilityDiagnostic> {
        self.diagnostics
    }

    pub fn failure(&self) -> Option<&str> {
        self.failures.first().map(String::as_str)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanCapabilityRequirement {
    pub capability: &'static str,
    pub fields: &'static [u32],
}

impl VulkanCapabilityRequirement {
    pub fn satisfied(self, available: impl Fn(u32) -> bool) -> bool {
        self.fields.iter().any(|field| available(*field))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanCapabilityRule {
    pub capability: &'static str,
    pub extension: &'static str,
    pub feature_structure: i32,
    pub action: CapabilityAction,
    pub message: &'static str,
    pub requires: &'static [&'static str],
    pub requirements: &'static [VulkanCapabilityRequirement],
}

impl VulkanCapabilityRule {
    pub fn uses_feature(&self, feature: &str) -> bool {
        self.requirements
            .iter()
            .any(|requirement| requirement.capability == feature)
    }

    pub fn uses_any(&self, features: &[String]) -> bool {
        self.requirements.iter().any(|requirement| {
            features
                .iter()
                .any(|feature| feature == requirement.capability)
        })
    }

    pub fn matches_extension(&self, extension: &str) -> bool {
        self.extension == extension || extension_aliases(self.extension).contains(&extension)
    }

    pub fn extension_candidates(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.extension).chain(extension_aliases(self.extension).iter().copied())
    }
}

fn extension_aliases(extension: &str) -> &'static [&'static str] {
    match extension {
        "VK_KHR_robustness2" => &["VK_EXT_robustness2"],
        "VK_EXT_robustness2" => &["VK_KHR_robustness2"],
        "VK_EXT_shader_subgroup_partitioned" => &["VK_NV_shader_subgroup_partitioned"],
        "VK_NV_shader_subgroup_partitioned" => &["VK_EXT_shader_subgroup_partitioned"],
        "VK_KHR_pipeline_library_group_handles" => &["VK_EXT_pipeline_library_group_handles"],
        "VK_EXT_pipeline_library_group_handles" => &["VK_KHR_pipeline_library_group_handles"],
        "VK_KHR_fragment_shader_barycentric" => &["VK_NV_fragment_shader_barycentric"],
        "VK_NV_fragment_shader_barycentric" => &["VK_KHR_fragment_shader_barycentric"],
        "VK_KHR_depth_clamp_zero_one" => &["VK_EXT_depth_clamp_zero_one"],
        "VK_EXT_depth_clamp_zero_one" => &["VK_KHR_depth_clamp_zero_one"],
        _ => &[],
    }
}

const fn requirement(
    capability: &'static str,
    fields: &'static [u32],
) -> VulkanCapabilityRequirement {
    VulkanCapabilityRequirement { capability, fields }
}

const SHADER_SPLIT_BARRIER_FEATURES: i32 = 1_000_305_000;
const SHADER_ABORT_FEATURES: i32 = 1_000_233_000;
const SHADER_CONSTANT_DATA_FEATURES: i32 = 1_000_231_000;
const ELAPSED_TIMER_QUERY_FEATURES: i32 = 1_000_173_000;
const YCBCR_IMAGE_MIPMAPS_FEATURES: i32 = 1_000_714_000;
const SHADER_BFLOAT16_FEATURES: i32 = 1_000_141_000;
const SHADER_FLOAT8_FEATURES: i32 = 1_000_567_000;
const SHADER_OCP_MICROSCALING_FEATURES: i32 = 1_000_672_000;
const SHADER_REPLICATED_COMPOSITES_FEATURES: i32 = 1_000_564_000;
const SHADER_FMA_FEATURES: i32 = 1_000_579_000;
const SHADER_64BIT_INDEXING_FEATURES: i32 = 1_000_627_000;
const RAW_ACCESS_CHAINS_FEATURES: i32 = 1_000_555_000;
const COOPERATIVE_MATRIX_FEATURES: i32 = 1_000_506_000;
const COOPERATIVE_MATRIX_MAINTENANCE1_FEATURES: i32 = 1_000_659_000;
const COOPERATIVE_MATRIX_LAYOUTS_FEATURES: i32 = 1_000_670_000;
const COOPERATIVE_MATRIX2_FEATURES: i32 = 1_000_593_000;
const COOPERATIVE_MATRIX_DECODE_VECTOR_FEATURES: i32 = 1_000_689_000;
const SHADER_CLOCK_FEATURES: i32 = 1_000_181_000;
const SHADER_EARLY_LATE_FRAGMENT_TESTS_EXT_FEATURES: i32 = 1_000_705_000;
const SHADER_EARLY_LATE_FRAGMENT_TESTS_AMD_FEATURES: i32 = 1_000_321_000;
const ROBUSTNESS2_FEATURES: i32 = 1_000_286_000;
const COOPERATIVE_VECTOR_NV_FEATURES: i32 = 1_000_491_000;
const COOPERATIVE_VECTOR_EXT_FEATURES: i32 = 1_000_699_000;
const UNTYPED_POINTERS_FEATURES: i32 = 1_000_387_000;
const SHADER_LONG_VECTOR_FEATURES: i32 = 1_000_635_000;
const PUSH_CONSTANT_BANK_FEATURES: i32 = 1_000_580_001;
const SHADER_UNIFORM_BUFFER_UNSIZED_ARRAY_FEATURES: i32 = 1_000_642_000;
const DEVICE_ADDRESS_COMMANDS_FEATURES: i32 = 1_000_318_006;
const SHADER_SUBGROUP_PARTITIONED_FEATURES: i32 = 1_000_662_000;
const MULTI_LEVEL_ACCELERATION_STRUCTURE_FEATURES: i32 = 1_000_648_000;
const PIPELINE_LIBRARY_GROUP_HANDLES_FEATURES: i32 = 1_000_498_000;
const IMAGE_TILING_CONTROL_FEATURES: i32 = 1_000_687_000;
const SHADER_TILE_IMAGE_FEATURES: i32 = 1_000_395_000;
const RAY_TRACING_INVOCATION_REORDER_NV_FEATURES: i32 = 1_000_490_000;
const RAY_TRACING_INVOCATION_REORDER_EXT_FEATURES: i32 = 1_000_581_000;
const VERTEX_ADDRESS_BINDING_UNRESTRICTED_FEATURES: i32 = 1_000_679_000;
const COOPERATIVE_MATRIX_CONVERSION_FEATURES: i32 = 1_000_172_000;
const SHADER_MIXED_FLOAT_DOT_PRODUCT_FEATURES: i32 = 1_000_673_000;
const INTERNALLY_SYNCHRONIZED_QUEUES_FEATURES: i32 = 1_000_504_000;
const IMAGE_PROCESSING_3_FEATURES: i32 = 1_000_303_000;
const SHADER_MULTIPLE_WAIT_QUEUES_FEATURES: i32 = 1_000_304_000;
const ZERO_INITIALIZE_DEVICE_MEMORY_FEATURES: i32 = 1_000_620_000;
const EXTENDED_FLAGS_FEATURES: i32 = 1_000_668_004;
const PRIMITIVE_RESTART_INDEX_FEATURES: i32 = 1_000_678_000;
const MAINTENANCE_12_FEATURES: i32 = 1_000_680_000;
const BUFFER_DEVICE_ADDRESS_ALIGNMENT_FEATURES: i32 = 1_000_709_000;
const VIDEO_ENCODE_FEEDBACK_2_FEATURES: i32 = 1_000_598_000;
const VIDEO_ENCODE_RATE_LIMITED_QUANTIZATION_MAP_FEATURES: i32 = 1_000_717_000;
const PERFORMANCE_COUNTERS_BY_REGION_FEATURES: i32 = 1_000_605_000;
const PIPELINE_ROBUSTNESS_FEATURES: i32 = 1_000_068_001;
const DEPTH_BIAS_CONTROL_FEATURES: i32 = 1_000_283_000;
const COLOR_WRITE_ENABLE_FEATURES: i32 = 1_000_381_000;
const BLEND_OPERATION_ADVANCED_FEATURES: i32 = 1_000_148_000;
const BORDER_COLOR_SWIZZLE_FEATURES: i32 = 1_000_411_000;
const ATTACHMENT_FEEDBACK_LOOP_LAYOUT_FEATURES: i32 = 1_000_339_000;
const UNIFIED_IMAGE_LAYOUTS_FEATURES: i32 = 1_000_527_000;
const SCHEDULING_CONTROLS_FEATURES: i32 = 1_000_417_001;
const FRAGMENT_SHADER_BARYCENTRIC_FEATURES: i32 = 1_000_203_000;
const SHADER_QUAD_CONTROL_FEATURES: i32 = 1_000_235_000;
const WORKGROUP_MEMORY_EXPLICIT_LAYOUT_FEATURES: i32 = 1_000_336_000;
const PRIMITIVE_TOPOLOGY_LIST_RESTART_FEATURES: i32 = 1_000_356_000;
const FRAME_BOUNDARY_FEATURES: i32 = 1_000_375_000;
const OPACITY_MICROMAP_FEATURES_EXT: i32 = 1_000_396_005;
const DISPLACEMENT_MICROMAP_FEATURES_NV: i32 = 1_000_397_000;
const SHADER_SUBGROUP_ROTATE_FEATURES: i32 = 1_000_416_000;
const DEPTH_CLAMP_ZERO_ONE_FEATURES: i32 = 1_000_421_000;
const RAY_TRACING_LINEAR_SWEPT_SPHERES_FEATURES_NV: i32 = 1_000_429_008;
const IMAGE_PROCESSING_FEATURES_QCOM: i32 = 1_000_440_000;
const TENSOR_FEATURES_ARM: i32 = 1_000_460_009;
const RAY_TRACING_POSITION_FETCH_FEATURES: i32 = 1_000_481_000;
const IMAGE_PROCESSING_2_FEATURES_QCOM: i32 = 1_000_518_000;
const SHADER_EXPECT_ASSUME_FEATURES: i32 = 1_000_544_000;
const SHADER_ATOMIC_FLOAT16_VECTOR_FEATURES_NV: i32 = 1_000_563_000;
const CLUSTER_ACCELERATION_STRUCTURE_FEATURES_NV: i32 = 1_000_569_000;
const PIPELINE_OPACITY_MICROMAP_FEATURES_ARM: i32 = 1_000_596_000;
const OPACITY_MICROMAP_FEATURES_KHR: i32 = 1_000_623_000;

pub const VULKAN_CAPABILITY_RULES: &[VulkanCapabilityRule] = &[
    VulkanCapabilityRule {
        capability: "shader-split-barrier",
        extension: "VK_EXT_shader_split_barrier",
        feature_structure: SHADER_SPLIT_BARRIER_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_EXT_shader_split_barrier, so replay lowers split barrier shaders to ordinary control barriers",
        requires: &[],
        requirements: &[requirement("SplitBarrierEXT", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-abort",
        extension: "VK_KHR_shader_abort",
        feature_structure: SHADER_ABORT_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_KHR_shader_abort, so replay replaces shader abort instructions with unreachable termination and cannot report shader abort messages",
        requires: &["VK_KHR_device_fault", "VK_KHR_shader_constant_data"],
        requirements: &[requirement("AbortKHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-constant-data",
        extension: "VK_KHR_shader_constant_data",
        feature_structure: SHADER_CONSTANT_DATA_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_KHR_shader_constant_data, so replay lowers constant data declarations to regular constants",
        requires: &[],
        requirements: &[requirement("ConstantDataKHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "elapsed-timer-query",
        extension: "VK_QCOM_elapsed_timer_query",
        feature_structure: ELAPSED_TIMER_QUERY_FEATURES,
        action: CapabilityAction::SkipQueries,
        message: "the replay device does not support VK_QCOM_elapsed_timer_query, so replay skips elapsed timer query pools and their commands",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "ycbcr-image-mipmaps",
        extension: "VK_NV_ycbcr_image_mipmaps",
        feature_structure: YCBCR_IMAGE_MIPMAPS_FEATURES,
        action: CapabilityAction::ClampViewLevels,
        message: "the replay device does not support VK_NV_ycbcr_image_mipmaps, so replay clamps multi-level YCbCr images and views to a single level",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "shader-bfloat16",
        extension: "VK_KHR_shader_bfloat16",
        feature_structure: SHADER_BFLOAT16_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_shader_bfloat16, so replay clears bfloat16 features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("BFloat16TypeKHR", &[0]),
            requirement("BFloat16ArithmeticEXT", &[0]),
            requirement("BFloat16DotProductKHR", &[1]),
            requirement("BFloat16CooperativeMatrixKHR", &[2]),
        ],
    },
    VulkanCapabilityRule {
        capability: "shader-float8",
        extension: "VK_EXT_shader_float8",
        feature_structure: SHADER_FLOAT8_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_shader_float8, so replay clears float8 features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("Float8EXT", &[0]),
            requirement("Float8CooperativeMatrixEXT", &[1]),
        ],
    },
    VulkanCapabilityRule {
        capability: "shader-ocp-microscaling",
        extension: "VK_EXT_shader_ocp_microscaling_types",
        feature_structure: SHADER_OCP_MICROSCALING_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_shader_ocp_microscaling_types, so replay clears microscaling type features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("Float4EXT", &[0]),
            requirement("Float6EXT", &[1]),
            requirement("Float8UnsignedE8M0EXT", &[2]),
            requirement("MXInt8EXT", &[3]),
            requirement("BitcastExtractEXT", &[0, 1]),
        ],
    },
    VulkanCapabilityRule {
        capability: "shader-replicated-composites",
        extension: "VK_EXT_shader_replicated_composites",
        feature_structure: SHADER_REPLICATED_COMPOSITES_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_EXT_shader_replicated_composites, so replay expands replicated composite instructions into ordinary composites",
        requires: &[],
        requirements: &[requirement("ReplicatedCompositesEXT", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-fma",
        extension: "VK_KHR_shader_fma",
        feature_structure: SHADER_FMA_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_KHR_shader_fma, so replay lowers fused multiply-add instructions to separate multiply and add instructions with different rounding",
        requires: &[],
        requirements: &[requirement("FMAKHR", &[0, 1, 2])],
    },
    VulkanCapabilityRule {
        capability: "shader-64bit-indexing",
        extension: "VK_EXT_shader_64bit_indexing",
        feature_structure: SHADER_64BIT_INDEXING_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_shader_64bit_indexing, so replay clears 64-bit indexing features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("Shader64BitIndexingEXT", &[0])],
    },
    VulkanCapabilityRule {
        capability: "raw-access-chains",
        extension: "VK_NV_raw_access_chains",
        feature_structure: RAW_ACCESS_CHAINS_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_raw_access_chains, so replay clears raw access chain features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("RawAccessChainsNV", &[0])],
    },
    VulkanCapabilityRule {
        capability: "cooperative-matrix",
        extension: "VK_KHR_cooperative_matrix",
        feature_structure: COOPERATIVE_MATRIX_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_cooperative_matrix, so replay clears cooperative matrix features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("CooperativeMatrixKHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "cooperative-matrix-maintenance1",
        extension: "VK_EXT_cooperative_matrix_maintenance1",
        feature_structure: COOPERATIVE_MATRIX_MAINTENANCE1_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_cooperative_matrix_maintenance1, so replay clears cooperative matrix maintenance features that the captured shaders do not use",
        requires: &["VK_KHR_cooperative_matrix"],
        requirements: &[
            requirement("CooperativeMatrixReductionsEXT", &[1]),
            requirement("CooperativeMatrixConversionsEXT", &[2]),
            requirement("CooperativeMatrixPerElementOperationsEXT", &[3]),
            requirement("CooperativeMatrixGetCoordinateEXT", &[4]),
        ],
    },
    VulkanCapabilityRule {
        capability: "cooperative-matrix-layouts",
        extension: "VK_ARM_cooperative_matrix_layouts",
        feature_structure: COOPERATIVE_MATRIX_LAYOUTS_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_ARM_cooperative_matrix_layouts, so replay clears cooperative matrix layout features that the captured shaders do not use",
        requires: &["VK_KHR_cooperative_matrix"],
        requirements: &[requirement("CooperativeMatrixLayoutsARM", &[0])],
    },
    VulkanCapabilityRule {
        capability: "cooperative-matrix2",
        extension: "VK_NV_cooperative_matrix2",
        feature_structure: COOPERATIVE_MATRIX2_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_cooperative_matrix2, so replay clears cooperative matrix tensor features that the captured shaders do not use",
        requires: &["VK_KHR_cooperative_matrix"],
        requirements: &[
            requirement("CooperativeMatrixTensorAddressingNV", &[5]),
            requirement("CooperativeMatrixBlockLoadsNV", &[6]),
            requirement("CooperativeMatrixConversionsNV", &[3]),
            requirement("CooperativeMatrixReductionsNV", &[2]),
            requirement("CooperativeMatrixPerElementOperationsNV", &[4]),
            requirement("TensorAddressingNV", &[5]),
        ],
    },
    VulkanCapabilityRule {
        capability: "cooperative-matrix-decode-vector",
        extension: "VK_NV_cooperative_matrix_decode_vector",
        feature_structure: COOPERATIVE_MATRIX_DECODE_VECTOR_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_cooperative_matrix_decode_vector, so replay clears vector decode features that the captured shaders do not use",
        requires: &["VK_NV_cooperative_matrix2"],
        requirements: &[requirement("CooperativeMatrixDecodeVectorNV", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-clock",
        extension: "VK_KHR_shader_clock",
        feature_structure: SHADER_CLOCK_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_shader_clock, so replay clears shader clock features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("ShaderClockKHR", &[0, 1])],
    },
    VulkanCapabilityRule {
        capability: "shader-early-and-late-fragment-tests-ext",
        extension: "VK_EXT_shader_early_and_late_fragment_tests",
        feature_structure: SHADER_EARLY_LATE_FRAGMENT_TESTS_EXT_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_EXT_shader_early_and_late_fragment_tests, so replay drops the early-and-late fragment test execution mode",
        requires: &[],
        requirements: &[requirement("ShaderEarlyAndLateFragmentTestsEXT", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-early-and-late-fragment-tests-amd",
        extension: "VK_AMD_shader_early_and_late_fragment_tests",
        feature_structure: SHADER_EARLY_LATE_FRAGMENT_TESTS_AMD_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_AMD_shader_early_and_late_fragment_tests, so replay drops the early-and-late fragment test execution mode",
        requires: &[],
        requirements: &[requirement("ShaderEarlyAndLateFragmentTestsAMD", &[0])],
    },
    VulkanCapabilityRule {
        capability: "robustness2",
        extension: "VK_KHR_robustness2",
        feature_structure: ROBUSTNESS2_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_robustness2, so replay clears captured robustness2 feature bits and cannot preserve null-descriptor or robust access guarantees",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "cooperative-vector-nv",
        extension: "VK_NV_cooperative_vector",
        feature_structure: COOPERATIVE_VECTOR_NV_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_cooperative_vector, so replay clears cooperative vector features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("CooperativeVectorNV", &[0]),
            requirement("CooperativeVectorTrainingNV", &[1]),
        ],
    },
    VulkanCapabilityRule {
        capability: "cooperative-vector",
        extension: "VK_EXT_cooperative_vector",
        feature_structure: COOPERATIVE_VECTOR_EXT_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_cooperative_vector, so replay clears cooperative vector features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("CooperativeVectorEXT", &[0]),
            requirement("CooperativeVectorTrainingEXT", &[1]),
        ],
    },
    VulkanCapabilityRule {
        capability: "shader-untyped-pointers",
        extension: "VK_KHR_shader_untyped_pointers",
        feature_structure: UNTYPED_POINTERS_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_shader_untyped_pointers, so replay clears untyped pointer features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("UntypedPointersKHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-long-vector",
        extension: "VK_EXT_shader_long_vector",
        feature_structure: SHADER_LONG_VECTOR_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_shader_long_vector, so replay clears long vector features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("LongVectorEXT", &[0])],
    },
    VulkanCapabilityRule {
        capability: "push-constant-bank",
        extension: "VK_NV_push_constant_bank",
        feature_structure: PUSH_CONSTANT_BANK_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_push_constant_bank, so replay clears push constant bank features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("PushConstantBanksNV", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-uniform-buffer-unsized-array",
        extension: "VK_EXT_shader_uniform_buffer_unsized_array",
        feature_structure: SHADER_UNIFORM_BUFFER_UNSIZED_ARRAY_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_shader_uniform_buffer_unsized_array, so replay clears unsized uniform buffer array features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("ShaderUniformBufferUnsizedArrayEXT", &[0])],
    },
    VulkanCapabilityRule {
        capability: "device-address-commands",
        extension: "VK_KHR_device_address_commands",
        feature_structure: DEVICE_ADDRESS_COMMANDS_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_device_address_commands, so replay clears buffer device address command features that the capture does not use",
        requires: &[],
        requirements: &[requirement("DeviceAddressCommandsKHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-subgroup-partitioned",
        extension: "VK_EXT_shader_subgroup_partitioned",
        feature_structure: SHADER_SUBGROUP_PARTITIONED_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_shader_subgroup_partitioned, so replay clears subgroup partitioned features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("GroupNonUniformPartitionedEXT", &[0]),
            requirement("GroupNonUniformPartitionedNV", &[0]),
        ],
    },
    VulkanCapabilityRule {
        capability: "multi-level-acceleration-structure",
        extension: "VK_AMDX_multi_level_acceleration_structure",
        feature_structure: MULTI_LEVEL_ACCELERATION_STRUCTURE_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_AMDX_multi_level_acceleration_structure, so replay clears multi-level acceleration structure features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("RayTracingMultiLevelAccelerationStructureAMDX", &[0]),
            requirement("RayQueryMultiLevelAccelerationStructureAMDX", &[0]),
        ],
    },
    VulkanCapabilityRule {
        capability: "pipeline-library-group-handles",
        extension: "VK_KHR_pipeline_library_group_handles",
        feature_structure: PIPELINE_LIBRARY_GROUP_HANDLES_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_KHR_pipeline_library_group_handles, so replay drops captured ray tracing library group handle queries",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "image-tiling-control",
        extension: "VK_EXT_image_tiling_control",
        feature_structure: IMAGE_TILING_CONTROL_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_image_tiling_control, so replay creates captured images with the default tiling arrangement",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "shader-tile-image",
        extension: "VK_EXT_shader_tile_image",
        feature_structure: SHADER_TILE_IMAGE_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_shader_tile_image, so replay clears shader tile image features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("TileImageColorReadAccessEXT", &[0]),
            requirement("TileImageDepthReadAccessEXT", &[1]),
            requirement("TileImageStencilReadAccessEXT", &[2]),
        ],
    },
    VulkanCapabilityRule {
        capability: "ray-tracing-invocation-reorder-ext",
        extension: "VK_EXT_ray_tracing_invocation_reorder",
        feature_structure: RAY_TRACING_INVOCATION_REORDER_EXT_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_ray_tracing_invocation_reorder, so replay clears invocation reorder features that the captured shaders do not use",
        requires: &["VK_KHR_ray_tracing_pipeline"],
        requirements: &[requirement("ShaderInvocationReorderEXT", &[0])],
    },
    VulkanCapabilityRule {
        capability: "ray-tracing-invocation-reorder-nv",
        extension: "VK_NV_ray_tracing_invocation_reorder",
        feature_structure: RAY_TRACING_INVOCATION_REORDER_NV_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_ray_tracing_invocation_reorder, so replay clears invocation reorder features that the captured shaders do not use",
        requires: &["VK_NV_ray_tracing"],
        requirements: &[requirement("ShaderInvocationReorderNV", &[0])],
    },
    VulkanCapabilityRule {
        capability: "vertex-address-binding-unrestricted",
        extension: "VK_EXT_vertex_address_binding_unrestricted",
        feature_structure: VERTEX_ADDRESS_BINDING_UNRESTRICTED_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_vertex_address_binding_unrestricted, so replay drops unrestricted vertex buffer address binding",
        requires: &["VK_KHR_device_address_commands"],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "cooperative-matrix-conversion",
        extension: "VK_QCOM_cooperative_matrix_conversion",
        feature_structure: COOPERATIVE_MATRIX_CONVERSION_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_QCOM_cooperative_matrix_conversion, so replay clears cooperative matrix conversion features that the captured shaders do not use",
        requires: &["VK_KHR_cooperative_matrix"],
        requirements: &[requirement("CooperativeMatrixConversionQCOM", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-mixed-float-dot-product",
        extension: "VK_VALVE_shader_mixed_float_dot_product",
        feature_structure: SHADER_MIXED_FLOAT_DOT_PRODUCT_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_VALVE_shader_mixed_float_dot_product, so replay clears mixed float dot product features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("DotProductFloat16AccFloat32VALVE", &[0]),
            requirement("DotProductFloat16AccFloat16VALVE", &[1]),
            requirement("DotProductBFloat16AccVALVE", &[2]),
            requirement("DotProductFloat8AccFloat32VALVE", &[3]),
        ],
    },
    VulkanCapabilityRule {
        capability: "internally-synchronized-queues",
        extension: "VK_KHR_internally_synchronized_queues",
        feature_structure: INTERNALLY_SYNCHRONIZED_QUEUES_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_KHR_internally_synchronized_queues, so replay creates captured queues with external synchronization",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "image-processing3",
        extension: "VK_QCOM_image_processing3",
        feature_structure: IMAGE_PROCESSING_3_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_QCOM_image_processing3, so replay clears image gather features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("ImageGatherLinearQCOM", &[0]),
            requirement("ImageGatherExtendedModesQCOM", &[1]),
        ],
    },
    VulkanCapabilityRule {
        capability: "shader-multiple-wait-queues",
        extension: "VK_QCOM_shader_multiple_wait_queues",
        feature_structure: SHADER_MULTIPLE_WAIT_QUEUES_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_QCOM_shader_multiple_wait_queues, so replay clears shader multiple wait queue features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("MultipleWaitQueuesQCOM", &[0])],
    },
    VulkanCapabilityRule {
        capability: "zero-initialize-device-memory",
        extension: "VK_EXT_zero_initialize_device_memory",
        feature_structure: ZERO_INITIALIZE_DEVICE_MEMORY_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_zero_initialize_device_memory, so replay clears zero-initialize allocation flags and treats zero-initialized image layouts as undefined",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "extended-flags",
        extension: "VK_KHR_extended_flags",
        feature_structure: EXTENDED_FLAGS_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_KHR_extended_flags, so replay converts captured extended flag structures to legacy 32-bit flags",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "primitive-restart-index",
        extension: "VK_EXT_primitive_restart_index",
        feature_structure: PRIMITIVE_RESTART_INDEX_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_primitive_restart_index, so replay clears the captured custom primitive restart index feature",
        requires: &[],
        requirements: &[requirement("PrimitiveRestartIndex", &[0])],
    },
    VulkanCapabilityRule {
        capability: "maintenance12",
        extension: "VK_KHR_maintenance12",
        feature_structure: MAINTENANCE_12_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_KHR_maintenance12, so replay supplies explicit queue priorities and cannot preserve single-aspect depth/stencil transfer behavior",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "buffer-device-address-allocation-alignment",
        extension: "VK_VALVE_buffer_device_address_allocation_alignment",
        feature_structure: BUFFER_DEVICE_ADDRESS_ALIGNMENT_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_VALVE_buffer_device_address_allocation_alignment, so replay clears the captured buffer device address allocation alignment feature",
        requires: &[],
        requirements: &[requirement(
            "BufferDeviceAddressAllocationAlignmentVALVE",
            &[0],
        )],
    },
    VulkanCapabilityRule {
        capability: "tensor-controls",
        extension: "VK_ARM_tensor_controls",
        feature_structure: 0,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_ARM_tensor_controls, so replay cannot recreate explicit tensor tilings or rolling backing",
        requires: &["VK_ARM_tensors"],
        requirements: &[requirement("TensorControlsARM", &[0])],
    },
    VulkanCapabilityRule {
        capability: "video-encode-feedback2",
        extension: "VK_KHR_video_encode_feedback2",
        feature_structure: VIDEO_ENCODE_FEEDBACK_2_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_video_encode_feedback2, so replay drops per-partition video encode feedback and the newer feedback bits",
        requires: &["VK_KHR_video_encode_queue"],
        requirements: &[requirement("VideoEncodeFeedback2KHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "video-encode-rate-limited-quantization-map",
        extension: "VK_NV_video_encode_rate_limited_quantization_map",
        feature_structure: VIDEO_ENCODE_RATE_LIMITED_QUANTIZATION_MAP_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_video_encode_rate_limited_quantization_map, so replay drops captured rate-limited quantization map requests",
        requires: &["VK_KHR_video_encode_quantization_map"],
        requirements: &[requirement("VideoEncodeRateLimitedQuantizationMapNV", &[0])],
    },
    VulkanCapabilityRule {
        capability: "img-filter-linear-2d",
        extension: "VK_IMG_filter_linear_2d",
        feature_structure: 0,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_IMG_filter_linear_2d, so replay drops its captured 2D linear filter format capability",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "performance-counters-by-region",
        extension: "VK_ARM_performance_counters_by_region",
        feature_structure: PERFORMANCE_COUNTERS_BY_REGION_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_ARM_performance_counters_by_region, so replay drops render pass performance counter region outputs",
        requires: &[],
        requirements: &[requirement("PerformanceCountersByRegionARM", &[0])],
    },
    VulkanCapabilityRule {
        capability: "image-drm-format-modifier",
        extension: "VK_EXT_image_drm_format_modifier",
        feature_structure: 0,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_image_drm_format_modifier, so replay recreates captured DRM format modifier images with optimal tiling",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "pipeline-robustness",
        extension: "VK_EXT_pipeline_robustness",
        feature_structure: PIPELINE_ROBUSTNESS_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_pipeline_robustness, so replay drops captured per-pipeline robustness state",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "depth-bias-control",
        extension: "VK_EXT_depth_bias_control",
        feature_structure: DEPTH_BIAS_CONTROL_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_depth_bias_control, so replay drops captured depth bias representation state",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "color-write-enable",
        extension: "VK_EXT_color_write_enable",
        feature_structure: COLOR_WRITE_ENABLE_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_color_write_enable, so replay drops captured static color write enables and writes every channel",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "blend-operation-advanced",
        extension: "VK_EXT_blend_operation_advanced",
        feature_structure: BLEND_OPERATION_ADVANCED_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_blend_operation_advanced, so replay drops captured advanced blend overlap and premultiplied state",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "border-color-swizzle",
        extension: "VK_EXT_border_color_swizzle",
        feature_structure: BORDER_COLOR_SWIZZLE_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_border_color_swizzle, so replay drops captured sampler border color component mapping",
        requires: &["VK_EXT_custom_border_color"],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "attachment-feedback-loop-layout",
        extension: "VK_EXT_attachment_feedback_loop_layout",
        feature_structure: ATTACHMENT_FEEDBACK_LOOP_LAYOUT_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_attachment_feedback_loop_layout, so replay drops captured attachment feedback loop layout usage",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "unified-image-layouts",
        extension: "VK_KHR_unified_image_layouts",
        feature_structure: UNIFIED_IMAGE_LAYOUTS_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_KHR_unified_image_layouts, so replay drops captured dynamic rendering attachment feedback loop overrides",
        requires: &["VK_EXT_attachment_feedback_loop_layout"],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "application-parameters",
        extension: "VK_EXT_application_parameters",
        feature_structure: 0,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_application_parameters, so replay cannot apply captured application parameters",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "memory-overallocation-behavior",
        extension: "VK_AMD_memory_overallocation_behavior",
        feature_structure: 0,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_AMD_memory_overallocation_behavior, so replay uses default device memory overallocation behavior",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "scheduling-controls",
        extension: "VK_ARM_scheduling_controls",
        feature_structure: SCHEDULING_CONTROLS_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_ARM_scheduling_controls, so replay drops the captured queue shader core count",
        requires: &["VK_ARM_shader_core_builtins"],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "fragment-shader-barycentric",
        extension: "VK_KHR_fragment_shader_barycentric",
        feature_structure: FRAGMENT_SHADER_BARYCENTRIC_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_fragment_shader_barycentric, so replay clears barycentric features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("FragmentBarycentricKHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-quad-control",
        extension: "VK_KHR_shader_quad_control",
        feature_structure: SHADER_QUAD_CONTROL_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_shader_quad_control, so replay clears quad control features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("QuadControlKHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "workgroup-memory-explicit-layout",
        extension: "VK_KHR_workgroup_memory_explicit_layout",
        feature_structure: WORKGROUP_MEMORY_EXPLICIT_LAYOUT_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_workgroup_memory_explicit_layout, so replay clears explicit workgroup layout features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("WorkgroupMemoryExplicitLayoutKHR", &[0]),
            requirement("WorkgroupMemoryExplicitLayout8BitAccessKHR", &[2]),
            requirement("WorkgroupMemoryExplicitLayout16BitAccessKHR", &[3]),
        ],
    },
    VulkanCapabilityRule {
        capability: "opacity-micromap-ext",
        extension: "VK_EXT_opacity_micromap",
        feature_structure: OPACITY_MICROMAP_FEATURES_EXT,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_opacity_micromap, so replay cannot recreate captured opacity micromaps or run shaders that read them",
        requires: &["VK_KHR_acceleration_structure"],
        requirements: &[
            requirement("RayTracingOpacityMicromapKHR", &[0]),
            requirement("RayTracingOpacityMicromapExecutionModeKHR", &[0]),
        ],
    },
    VulkanCapabilityRule {
        capability: "opacity-micromap-khr",
        extension: "VK_KHR_opacity_micromap",
        feature_structure: OPACITY_MICROMAP_FEATURES_KHR,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_opacity_micromap, so replay cannot recreate captured opacity micromaps or run shaders that read them",
        requires: &[
            "VK_KHR_acceleration_structure",
            "VK_KHR_device_address_commands",
        ],
        requirements: &[
            requirement("RayTracingOpacityMicromapKHR", &[0]),
            requirement("RayTracingOpacityMicromapExecutionModeKHR", &[0]),
        ],
    },
    VulkanCapabilityRule {
        capability: "displacement-micromap",
        extension: "VK_NV_displacement_micromap",
        feature_structure: DISPLACEMENT_MICROMAP_FEATURES_NV,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_displacement_micromap, so replay cannot recreate captured displacement micromaps or run shaders that read them",
        requires: &[],
        requirements: &[
            requirement("DisplacementMicromapNV", &[0]),
            requirement("RayTracingDisplacementMicromapNV", &[0]),
        ],
    },
    VulkanCapabilityRule {
        capability: "shader-subgroup-rotate",
        extension: "VK_KHR_shader_subgroup_rotate",
        feature_structure: SHADER_SUBGROUP_ROTATE_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_shader_subgroup_rotate, so replay clears subgroup rotate features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("GroupNonUniformRotateKHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "ray-tracing-position-fetch",
        extension: "VK_KHR_ray_tracing_position_fetch",
        feature_structure: RAY_TRACING_POSITION_FETCH_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_ray_tracing_position_fetch, so replay clears position fetch features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("RayTracingPositionFetchKHR", &[0]),
            requirement("RayQueryPositionFetchKHR", &[0]),
        ],
    },
    VulkanCapabilityRule {
        capability: "ray-tracing-linear-swept-spheres",
        extension: "VK_NV_ray_tracing_linear_swept_spheres",
        feature_structure: RAY_TRACING_LINEAR_SWEPT_SPHERES_FEATURES_NV,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_ray_tracing_linear_swept_spheres, so replay clears sphere and linear swept sphere features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("RayTracingSpheresGeometryNV", &[0]),
            requirement("RayTracingLinearSweptSpheresGeometryNV", &[1]),
        ],
    },
    VulkanCapabilityRule {
        capability: "cluster-acceleration-structure",
        extension: "VK_NV_cluster_acceleration_structure",
        feature_structure: CLUSTER_ACCELERATION_STRUCTURE_FEATURES_NV,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_cluster_acceleration_structure, so replay clears cluster acceleration structure features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement(
            "RayTracingClusterAccelerationStructureNV",
            &[0],
        )],
    },
    VulkanCapabilityRule {
        capability: "image-processing",
        extension: "VK_QCOM_image_processing",
        feature_structure: IMAGE_PROCESSING_FEATURES_QCOM,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_QCOM_image_processing, so replay clears image processing features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("TextureSampleWeightedQCOM", &[0]),
            requirement("TextureBoxFilterQCOM", &[1]),
            requirement("TextureBlockMatchQCOM", &[2]),
        ],
    },
    VulkanCapabilityRule {
        capability: "image-processing2",
        extension: "VK_QCOM_image_processing2",
        feature_structure: IMAGE_PROCESSING_2_FEATURES_QCOM,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_QCOM_image_processing2, so replay clears block match window features that the captured shaders do not use",
        requires: &["VK_QCOM_image_processing"],
        requirements: &[requirement("TextureBlockMatch2QCOM", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-expect-assume",
        extension: "VK_KHR_shader_expect_assume",
        feature_structure: SHADER_EXPECT_ASSUME_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_KHR_shader_expect_assume, so replay lowers expect and assume instructions to plain copies and no-ops",
        requires: &[],
        requirements: &[requirement("ExpectAssumeKHR", &[0])],
    },
    VulkanCapabilityRule {
        capability: "shader-atomic-float16-vector",
        extension: "VK_NV_shader_atomic_float16_vector",
        feature_structure: SHADER_ATOMIC_FLOAT16_VECTOR_FEATURES_NV,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_NV_shader_atomic_float16_vector, so replay clears float16 vector atomic features that the captured shaders do not use",
        requires: &[],
        requirements: &[requirement("AtomicFloat16VectorNV", &[0])],
    },
    VulkanCapabilityRule {
        capability: "tensors-arm",
        extension: "VK_ARM_tensors",
        feature_structure: TENSOR_FEATURES_ARM,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_ARM_tensors, so replay clears tensor shader features that the captured shaders do not use",
        requires: &[],
        requirements: &[
            requirement("TensorsARM", &[1]),
            requirement("StorageTensorArrayDynamicIndexingARM", &[2]),
            requirement("StorageTensorArrayNonUniformIndexingARM", &[3]),
        ],
    },
    VulkanCapabilityRule {
        capability: "primitive-topology-list-restart",
        extension: "VK_EXT_primitive_topology_list_restart",
        feature_structure: PRIMITIVE_TOPOLOGY_LIST_RESTART_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_EXT_primitive_topology_list_restart, so replay clears list topology primitive restart features that the capture does not use",
        requires: &[],
        requirements: &[
            requirement("PrimitiveTopologyListRestart", &[0]),
            requirement("PrimitiveTopologyPatchListRestart", &[1]),
        ],
    },
    VulkanCapabilityRule {
        capability: "depth-clamp-zero-one",
        extension: "VK_KHR_depth_clamp_zero_one",
        feature_structure: DEPTH_CLAMP_ZERO_ONE_FEATURES,
        action: CapabilityAction::RequireSupport,
        message: "the replay device does not support VK_KHR_depth_clamp_zero_one, so replay clears the captured zero-to-one depth clamp feature",
        requires: &[],
        requirements: &[requirement("DepthClampZeroOne", &[0])],
    },
    VulkanCapabilityRule {
        capability: "frame-boundary",
        extension: "VK_EXT_frame_boundary",
        feature_structure: FRAME_BOUNDARY_FEATURES,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_EXT_frame_boundary, so replay drops the captured frame boundary feature and its submit metadata",
        requires: &[],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "pipeline-opacity-micromap",
        extension: "VK_ARM_pipeline_opacity_micromap",
        feature_structure: PIPELINE_OPACITY_MICROMAP_FEATURES_ARM,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_ARM_pipeline_opacity_micromap, so replay drops the captured pipeline opacity micromap feature and its disallow flag",
        requires: &["VK_EXT_opacity_micromap"],
        requirements: &[],
    },
    VulkanCapabilityRule {
        capability: "object-refresh",
        extension: "VK_KHR_object_refresh",
        feature_structure: 0,
        action: CapabilityAction::ClearFeature,
        message: "the replay device does not support VK_KHR_object_refresh, which is a Vulkan SC extension, so replay drops it and forwards captured refresh commands without recording them",
        requires: &[],
        requirements: &[],
    },
];

pub fn vulkan_capability_degraded(
    rule: &VulkanCapabilityRule,
    message: impl Into<String>,
) -> CapabilityDiagnostic {
    CapabilityDiagnostic::degraded(
        GraphicsApi::Vulkan,
        rule.capability,
        rule.extension,
        rule.action,
        message,
    )
}

pub fn vulkan_capability_required(
    rule: &VulkanCapabilityRule,
    message: impl Into<String>,
) -> CapabilityDiagnostic {
    CapabilityDiagnostic::required(
        GraphicsApi::Vulkan,
        rule.capability,
        rule.extension,
        rule.action,
        message,
    )
}

pub fn vulkan_rule_by_extension(extension: &str) -> Option<&'static VulkanCapabilityRule> {
    VULKAN_CAPABILITY_RULES
        .iter()
        .find(|rule| rule.matches_extension(extension))
}

pub fn vulkan_shader_capability_risk(rule: &VulkanCapabilityRule) -> CapabilityDiagnostic {
    if rule.action == CapabilityAction::RequireSupport {
        CapabilityDiagnostic {
            api: GraphicsApi::Vulkan,
            code: CODE_REPLAY_RISK,
            capability: rule.capability,
            subject: rule.extension.to_owned(),
            requirement: CapabilityRequirement::Required,
            action: rule.action,
            severity: CapabilitySeverity::Warning,
            message: format!(
                "the capture uses shaders that require {}, which replay cannot lower; replay fails on a device that does not offer it",
                rule.extension
            ),
        }
    } else {
        CapabilityDiagnostic::risk(
            GraphicsApi::Vulkan,
            rule.capability,
            rule.extension,
            rule.action,
            rule.message,
        )
    }
}

pub fn vulkan_capture_capability_risks(extensions: &[String]) -> Vec<CapabilityDiagnostic> {
    VULKAN_CAPABILITY_RULES
        .iter()
        .filter(|rule| {
            extensions
                .iter()
                .any(|extension| rule.extension == extension || rule.matches_extension(extension))
        })
        .map(|rule| {
            CapabilityDiagnostic::risk(
                GraphicsApi::Vulkan,
                rule.capability,
                rule.extension,
                rule.action,
                rule.message,
            )
        })
        .collect()
}
