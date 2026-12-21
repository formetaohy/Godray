use lampas_core::GraphicsApi;
use lampas_frame::Capture;
use lampas_image::PixelFormat;
use lampas_model::capability::{CapabilityDiagnostic, VULKAN_CAPABILITY_RULES};
use lampas_model::vulkan::{Object, QueryKind, SHADER_CODE_TYPE_SPIRV};

fn push_risk(risks: &mut Vec<CapabilityDiagnostic>, extension: &str) {
    if let Some(rule) = VULKAN_CAPABILITY_RULES
        .iter()
        .find(|rule| rule.extension == extension)
    {
        risks.push(CapabilityDiagnostic::risk(
            GraphicsApi::Vulkan,
            rule.capability,
            rule.extension,
            rule.action,
            rule.message,
        ));
    }
}

fn shader_uses(words: &[u32], extension: &str, capability: u32, opcodes: &[u16]) -> bool {
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return false;
    }
    let mut cursor = 5usize;
    while cursor < words.len() {
        let header = words[cursor];
        let length = (header >> 16) as usize;
        let opcode = (header & 0xffff) as u16;
        if length == 0 || cursor + length > words.len() {
            break;
        }
        match opcode {
            10 => {
                let mut bytes = Vec::new();
                'words: for word in &words[cursor + 1..cursor + length] {
                    for byte in word.to_le_bytes() {
                        if byte == 0 {
                            break 'words;
                        }
                        bytes.push(byte);
                    }
                }
                if bytes == extension.as_bytes() {
                    return true;
                }
            }
            17 => {
                if words.get(cursor + 1).copied() == Some(capability) {
                    return true;
                }
            }
            _ => {
                if opcodes.contains(&opcode) {
                    return true;
                }
            }
        }
        cursor += length;
    }
    false
}

pub fn capability_risks(capture: &Capture) -> Vec<CapabilityDiagnostic> {
    let extensions: Vec<String> = capture
        .devices
        .iter()
        .flat_map(|device| device.enabled_extensions.iter().cloned())
        .collect();
    let mut risks = lampas_model::capability::vulkan_capture_capability_risks(&extensions);
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::Shader(shader) => {
                if shader_uses(&shader.code, "SPV_EXT_split_barrier", 6141, &[6142, 6143]) {
                    push_risk(&mut risks, "VK_EXT_shader_split_barrier");
                }
                if shader_uses(&shader.code, "SPV_KHR_abort", 5120, &[5121]) {
                    push_risk(&mut risks, "VK_KHR_shader_abort");
                }
                if shader_uses(&shader.code, "SPV_KHR_constant_data", 5146, &[5147, 5148]) {
                    push_risk(&mut risks, "VK_KHR_shader_constant_data");
                }
            }
            Object::ShaderObject(shader) if shader.code_type == SHADER_CODE_TYPE_SPIRV => {
                let words: Vec<u32> = shader
                    .code
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|chunk| u32::from_le_bytes(*chunk))
                    .collect();
                if shader_uses(&words, "SPV_EXT_split_barrier", 6141, &[6142, 6143]) {
                    push_risk(&mut risks, "VK_EXT_shader_split_barrier");
                }
                if shader_uses(&words, "SPV_KHR_abort", 5120, &[5121]) {
                    push_risk(&mut risks, "VK_KHR_shader_abort");
                }
                if shader_uses(&words, "SPV_KHR_constant_data", 5146, &[5147, 5148]) {
                    push_risk(&mut risks, "VK_KHR_shader_constant_data");
                }
            }
            Object::QueryPool(pool) if pool.kind == QueryKind::TimeElapsed => {
                push_risk(&mut risks, "VK_QCOM_elapsed_timer_query");
            }
            Object::Image(image) => {
                let planar = PixelFormat::from_vulkan_raw(image.effective_format())
                    .is_some_and(|format| format.plane_count().is_some());
                if planar && image.mip_levels > 1 {
                    push_risk(&mut risks, "VK_NV_ycbcr_image_mipmaps");
                }
            }
            Object::ImageView(view) if view.ycbcr_conversion.is_some() && view.level_count > 1 => {
                push_risk(&mut risks, "VK_NV_ycbcr_image_mipmaps");
            }
            _ => {}
        }
    }
    risks.sort();
    risks.dedup();
    risks
}
