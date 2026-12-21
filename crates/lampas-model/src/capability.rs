use lampas_core::GraphicsApi;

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
        .find(|rule| rule.extension == extension)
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
                .any(|extension| extension == rule.extension)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_rules_are_unique_and_degrade_into_diagnostics() {
        for (index, rule) in VULKAN_CAPABILITY_RULES.iter().enumerate() {
            assert!(
                VULKAN_CAPABILITY_RULES[..index]
                    .iter()
                    .all(|other| other.extension != rule.extension
                        && other.capability != rule.capability)
            );
            let diagnostic = vulkan_capability_degraded(rule, rule.message);
            assert_eq!(diagnostic.api, GraphicsApi::Vulkan);
            assert_eq!(diagnostic.capability, rule.capability);
            assert_eq!(diagnostic.subject, rule.extension);
            assert_eq!(diagnostic.action, rule.action);
            assert_eq!(diagnostic.severity, CapabilitySeverity::Warning);
        }
        let risks = vulkan_capture_capability_risks(&[
            "VK_KHR_shader_abort".to_owned(),
            "VK_KHR_swapchain".to_owned(),
        ]);
        assert_eq!(risks.len(), 1);
        assert_eq!(risks[0].capability, "shader-abort");
        assert_eq!(risks[0].subject, "VK_KHR_shader_abort");
        assert_eq!(risks[0].severity, CapabilitySeverity::Info);
    }

    #[test]
    fn negotiation_distinguishes_required_and_degradable_failures() {
        let mut negotiation = CapabilityNegotiation::new();
        assert!(negotiation.require(
            GraphicsApi::Vulkan,
            "required-ok",
            "first",
            CapabilityAction::ClearFeature,
            true,
            "unused",
        ));
        assert!(!negotiation.require(
            GraphicsApi::Vulkan,
            "required-missing",
            "second",
            CapabilityAction::ClearFeature,
            false,
            "required message",
        ));
        assert!(!negotiation.degrade(
            GraphicsApi::Vulkan,
            "degraded-missing",
            "third",
            CapabilityAction::SkipQueries,
            false,
            "degraded message",
        ));
        assert!(negotiation.degrade(
            GraphicsApi::Vulkan,
            "degraded-ok",
            "fourth",
            CapabilityAction::SkipQueries,
            true,
            "unused",
        ));
        assert_eq!(negotiation.failure(), Some("required message"));
        assert_eq!(negotiation.diagnostics().len(), 2);
        assert_eq!(
            negotiation.diagnostics()[0].requirement,
            CapabilityRequirement::Required
        );
        assert_eq!(
            negotiation.diagnostics()[0].severity,
            CapabilitySeverity::Error
        );
        assert_eq!(
            negotiation.diagnostics()[1].requirement,
            CapabilityRequirement::Degradable
        );
        assert_eq!(
            negotiation.diagnostics()[1].severity,
            CapabilitySeverity::Warning
        );
        assert_eq!(negotiation.diagnostics()[1].message, "degraded message");
    }
}
