use crate::context::Context;
use crate::error::Error;
use lampas_shader::lower::Supports;

const SHADER_SPLIT_BARRIER_EXTENSION: &str = "VK_EXT_shader_split_barrier";
const SHADER_ABORT_EXTENSION: &str = "VK_KHR_shader_abort";
const SHADER_CONSTANT_DATA_EXTENSION: &str = "VK_KHR_shader_constant_data";

pub(crate) fn supports(context: &Context) -> Supports {
    Supports {
        split_barrier: context.has_extension(SHADER_SPLIT_BARRIER_EXTENSION),
        shader_abort: context.has_extension(SHADER_ABORT_EXTENSION),
        constant_data: context.has_extension(SHADER_CONSTANT_DATA_EXTENSION),
        replicated_composites: context.has_extension("VK_EXT_shader_replicated_composites"),
        shader_fma: context.has_extension("VK_KHR_shader_fma"),
        early_late_fragment_tests_ext: context
            .has_extension("VK_EXT_shader_early_and_late_fragment_tests"),
        early_late_fragment_tests_amd: context
            .has_extension("VK_AMD_shader_early_and_late_fragment_tests"),
    }
}

pub(crate) fn lower_words(
    context: &Context,
    words: &[u32],
    subject: &str,
) -> Result<Option<Vec<u32>>, Error> {
    lampas_shader::lower::lower(words, supports(context)).map_err(|error| {
        Error::UnsupportedCapture(format!(
            "{subject} uses SPIR-V extensions the replay device does not support and replay could not lower them: {error}"
        ))
    })
}

pub(crate) fn lower_bytes(
    context: &Context,
    bytes: &[u8],
    subject: &str,
) -> Result<Option<Vec<u8>>, Error> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Ok(None);
    }
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    Ok(lower_words(context, &words, subject)?
        .map(|words| words.iter().flat_map(|word| word.to_le_bytes()).collect()))
}
