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
}

impl CapabilityAction {
    pub const fn name(self) -> &'static str {
        match self {
            Self::ClearFeature => "clear-feature",
            Self::SkipQueries => "skip-queries",
            Self::LowerShader => "lower-shader",
            Self::ClampViewLevels => "clamp-view-levels",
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
pub struct VulkanCapabilityRule {
    pub capability: &'static str,
    pub extension: &'static str,
    pub feature_structure: i32,
    pub action: CapabilityAction,
    pub message: &'static str,
}

const SHADER_SPLIT_BARRIER_FEATURES: i32 = 1_000_305_000;
const SHADER_ABORT_FEATURES: i32 = 1_000_233_000;
const SHADER_CONSTANT_DATA_FEATURES: i32 = 1_000_231_000;
const ELAPSED_TIMER_QUERY_FEATURES: i32 = 1_000_173_000;
const YCBCR_IMAGE_MIPMAPS_FEATURES: i32 = 1_000_714_000;

pub const VULKAN_CAPABILITY_RULES: &[VulkanCapabilityRule] = &[
    VulkanCapabilityRule {
        capability: "shader-split-barrier",
        extension: "VK_EXT_shader_split_barrier",
        feature_structure: SHADER_SPLIT_BARRIER_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_EXT_shader_split_barrier, so replay lowers split barrier shaders to ordinary control barriers",
    },
    VulkanCapabilityRule {
        capability: "shader-abort",
        extension: "VK_KHR_shader_abort",
        feature_structure: SHADER_ABORT_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_KHR_shader_abort, so replay replaces shader abort instructions with unreachable termination and cannot report shader abort messages",
    },
    VulkanCapabilityRule {
        capability: "shader-constant-data",
        extension: "VK_KHR_shader_constant_data",
        feature_structure: SHADER_CONSTANT_DATA_FEATURES,
        action: CapabilityAction::LowerShader,
        message: "the replay device does not support VK_KHR_shader_constant_data, so replay lowers constant data declarations to regular constants",
    },
    VulkanCapabilityRule {
        capability: "elapsed-timer-query",
        extension: "VK_QCOM_elapsed_timer_query",
        feature_structure: ELAPSED_TIMER_QUERY_FEATURES,
        action: CapabilityAction::SkipQueries,
        message: "the replay device does not support VK_QCOM_elapsed_timer_query, so replay skips elapsed timer query pools and their commands",
    },
    VulkanCapabilityRule {
        capability: "ycbcr-image-mipmaps",
        extension: "VK_NV_ycbcr_image_mipmaps",
        feature_structure: YCBCR_IMAGE_MIPMAPS_FEATURES,
        action: CapabilityAction::ClampViewLevels,
        message: "the replay device does not support VK_NV_ycbcr_image_mipmaps, so replay clamps multi-level YCbCr image views to a single level and cannot recreate multi-level YCbCr images",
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
