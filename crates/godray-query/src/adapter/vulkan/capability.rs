use godray_core::GraphicsApi;
use godray_image::PixelFormat;
use godray_model::capability::{
    CapabilityDiagnostic, VULKAN_CAPABILITY_RULES, vulkan_rule_by_extension,
    vulkan_shader_capability_risk,
};
use godray_model::vulkan::{Object, QueryKind, SHADER_CODE_TYPE_SPIRV};
use godray_vulkan::frame::Capture;

fn push_risk(risks: &mut Vec<CapabilityDiagnostic>, extension: &str) {
    if let Some(rule) = vulkan_rule_by_extension(extension) {
        risks.push(CapabilityDiagnostic::risk(
            GraphicsApi::Vulkan,
            rule.capability,
            rule.extension,
            rule.action,
            rule.message,
        ));
    }
}

fn push_shader_risks(risks: &mut Vec<CapabilityDiagnostic>, words: &[u32]) {
    let Ok(features) = godray_shader::scan_features(words) else {
        return;
    };
    for feature in features {
        for rule in VULKAN_CAPABILITY_RULES {
            if rule.uses_feature(&feature) {
                risks.push(vulkan_shader_capability_risk(rule));
            }
        }
    }
}

pub fn capability_risks(capture: &Capture) -> Vec<CapabilityDiagnostic> {
    let extensions: Vec<String> = capture
        .devices
        .iter()
        .flat_map(|device| device.enabled_extensions.iter().cloned())
        .collect();
    let mut risks = godray_model::capability::vulkan_capture_capability_risks(&extensions);
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::Shader(shader) => push_shader_risks(&mut risks, &shader.code),
            Object::ShaderObject(shader) if shader.code_type == SHADER_CODE_TYPE_SPIRV => {
                let words: Vec<u32> = shader
                    .code
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|chunk| u32::from_le_bytes(*chunk))
                    .collect();
                push_shader_risks(&mut risks, &words);
            }
            Object::QueryPool(pool) if pool.kind == QueryKind::TimeElapsed => {
                push_risk(&mut risks, "VK_QCOM_elapsed_timer_query");
            }
            Object::Image(image) => {
                let ycbcr = PixelFormat::from_vulkan_raw(image.effective_format())
                    .is_some_and(PixelFormat::requires_ycbcr_conversion);
                if ycbcr && image.mip_levels > 1 {
                    push_risk(&mut risks, "VK_NV_ycbcr_image_mipmaps");
                }
            }
            Object::ImageView(view) if view.ycbcr_conversion.is_some() && view.level_count > 1 => {
                push_risk(&mut risks, "VK_NV_ycbcr_image_mipmaps");
            }
            _ => {}
        }
    }
    risks.sort_by(|left, right| {
        right
            .severity
            .cmp(&left.severity)
            .then_with(|| left.capability.cmp(right.capability))
            .then_with(|| left.subject.cmp(&right.subject))
            .then_with(|| left.message.cmp(&right.message))
    });
    risks.dedup_by(|left, right| {
        left.capability == right.capability && left.subject == right.subject
    });
    risks
}
