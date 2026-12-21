pub fn spirv(name: &str) -> Result<Vec<u32>, String> {
    let bytes = crate::shader::bytecode(name)?;
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(format!(
            "{name} is not aligned SPIR-V ({} bytes)",
            bytes.len()
        ));
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect())
}
