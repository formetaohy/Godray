use lampas_shader::ShaderStage;
use lampas_shader::dxbc;
use lampas_shader::dxbc::reflect::Reflection as DxbcReflection;
use lampas_shader::dxil;
use lampas_shader::{ArrayShape, Binding, BindingKind};

use crate::{Error, MetalOptions};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingContract {
    pub space: u32,
    pub binding: u32,
    pub kind: BindingKind,
    pub array: ArrayShape,
    pub buffer_size: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contract {
    pub stage: Option<ShaderStage>,
    pub entry_point: Option<String>,
    pub bindings: Vec<BindingContract>,
    pub push_constants: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryContract {
    pub exports: std::collections::BTreeMap<String, Contract>,
}

fn kind_rank(kind: BindingKind) -> (u8, bool, bool, bool, bool, bool) {
    match kind {
        BindingKind::UniformBuffer => (0, false, false, false, false, false),
        BindingKind::StorageBuffer { read_only } => (1, read_only, false, false, false, false),
        BindingKind::SampledImage {
            depth,
            arrayed,
            multisampled,
            combined,
        } => (2, depth, arrayed, multisampled, combined, false),
        BindingKind::StorageImage { read_only } => (3, read_only, false, false, false, false),
        BindingKind::Sampler { comparison } => (4, comparison, false, false, false, false),
        BindingKind::AccelerationStructure => (5, false, false, false, false, false),
    }
}

fn array_rank(array: ArrayShape) -> (u8, u32) {
    match array {
        ArrayShape::Scalar => (0, 0),
        ArrayShape::Fixed(length) => (1, length),
        ArrayShape::Runtime => (2, 0),
    }
}

fn sort_bindings(bindings: &mut [BindingContract]) {
    bindings.sort_by_key(|binding| {
        (
            binding.space,
            binding.binding,
            kind_rank(binding.kind),
            array_rank(binding.array),
            binding.buffer_size,
        )
    });
}

fn format_binding(binding: &BindingContract) -> String {
    let array = match binding.array {
        ArrayShape::Scalar => "scalar".to_owned(),
        ArrayShape::Fixed(length) => format!("[{length}]"),
        ArrayShape::Runtime => "[]".to_owned(),
    };
    let size = binding
        .buffer_size
        .map_or_else(String::new, |size| format!(" size={size}"));
    format!(
        "set {} binding {} {} {array}{size}",
        binding.space,
        binding.binding,
        binding.kind.name()
    )
}

fn stage_name(stage: Option<ShaderStage>) -> String {
    stage.map_or_else(|| "-".to_owned(), |stage| stage.name().to_owned())
}

pub fn require_same(original: &Contract, replacement: &Contract) -> Result<(), Error> {
    if original.stage != replacement.stage {
        return Err(Error::Contract(format!(
            "shader stage is {}, captured shader is {}",
            stage_name(replacement.stage),
            stage_name(original.stage)
        )));
    }
    if original.entry_point.is_some() && original.entry_point != replacement.entry_point {
        return Err(Error::Contract(format!(
            "entry point is {}, captured shader is {}",
            replacement.entry_point.as_deref().unwrap_or("-"),
            original.entry_point.as_deref().unwrap_or("-")
        )));
    }
    if original.push_constants != replacement.push_constants {
        return Err(Error::Contract(format!(
            "push constant bytes is {}, captured shader has {}",
            replacement
                .push_constants
                .map_or_else(|| "-".to_owned(), |bytes| bytes.to_string()),
            original
                .push_constants
                .map_or_else(|| "-".to_owned(), |bytes| bytes.to_string())
        )));
    }
    type SlotBindings<'a> = (Vec<&'a BindingContract>, Vec<&'a BindingContract>);
    let mut slots: std::collections::BTreeMap<(u32, u32), SlotBindings<'_>> =
        std::collections::BTreeMap::new();
    for binding in &original.bindings {
        slots
            .entry((binding.space, binding.binding))
            .or_default()
            .0
            .push(binding);
    }
    for binding in &replacement.bindings {
        slots
            .entry((binding.space, binding.binding))
            .or_default()
            .1
            .push(binding);
    }
    for ((space, binding), (expected, actual)) in slots {
        if expected == actual {
            continue;
        }
        if expected.is_empty() {
            let found = actual
                .iter()
                .map(|binding| format_binding(binding))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Error::Contract(format!(
                "unexpected binding set {space} binding {binding}: {found}"
            )));
        }
        if actual.is_empty() {
            let missing = expected
                .iter()
                .map(|binding| format_binding(binding))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Error::Contract(format!("missing binding {missing}")));
        }
        let expected_text = expected
            .iter()
            .map(|binding| format_binding(binding))
            .collect::<Vec<_>>()
            .join(", ");
        let actual_text = actual
            .iter()
            .map(|binding| format_binding(binding))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Error::Contract(format!(
            "binding at set {space} binding {binding} is {actual_text}, captured shader has {expected_text}"
        )));
    }
    Ok(())
}

pub fn require_library_same(
    original: &LibraryContract,
    replacement: &LibraryContract,
) -> Result<(), Error> {
    for (name, original_contract) in &original.exports {
        let Some(replacement_contract) = replacement.exports.get(name) else {
            return Err(Error::Contract(format!(
                "compiled DXIL library omits captured export {name}"
            )));
        };
        require_same(original_contract, replacement_contract)
            .map_err(|error| Error::Contract(format!("export {name}: {error}")))?;
    }
    Ok(())
}

pub fn spirv_contract(
    words: &[u32],
    stage: ShaderStage,
    entry_point: &str,
) -> Result<Contract, Error> {
    let reflection = lampas_shader::Reflection::parse(words)?;
    let entry = reflection
        .entry_points
        .iter()
        .find(|entry| entry.name == entry_point && entry.stage == stage)
        .or_else(|| {
            reflection
                .entry_points
                .iter()
                .find(|entry| entry.name == entry_point)
        })
        .ok_or_else(|| {
            let found = reflection
                .entry_points
                .iter()
                .map(|entry| format!("{}:{}", entry.stage.name(), entry.name))
                .collect::<Vec<_>>()
                .join(", ");
            Error::Contract(format!(
                "compiled SPIR-V has no entry point {entry_point:?} (found {found})"
            ))
        })?;
    if entry.stage != stage {
        return Err(Error::Contract(format!(
            "entry point {entry_point:?} is a {} shader, expected {}",
            entry.stage.name(),
            stage.name()
        )));
    }
    let index = reflection
        .entry_points
        .iter()
        .position(|candidate| std::ptr::eq(candidate, entry))
        .expect("entry point belongs to reflection");
    let mut selected: Vec<&Binding> = reflection.bindings_of(index).unwrap_or_default();
    if selected.is_empty() && !reflection.bindings.is_empty() {
        selected = reflection.bindings.iter().collect();
    }
    let mut bindings: Vec<BindingContract> = selected
        .into_iter()
        .map(|binding| BindingContract {
            space: binding.group,
            binding: binding.binding,
            kind: binding.kind,
            array: binding.array,
            buffer_size: binding.buffer_size,
        })
        .collect();
    sort_bindings(&mut bindings);
    Ok(Contract {
        stage: Some(entry.stage),
        entry_point: Some(entry.name.clone()),
        bindings,
        push_constants: Some(reflection.push_constant_bytes),
    })
}

fn array_from_count(count: u32) -> ArrayShape {
    if count <= 1 {
        ArrayShape::Scalar
    } else {
        ArrayShape::Fixed(count)
    }
}

fn from_dxbc_reflection(reflection: &DxbcReflection, entry_point: Option<String>) -> Contract {
    let mut bindings: Vec<BindingContract> = reflection
        .bindings
        .iter()
        .map(|binding| {
            let buffer_size = binding
                .layout
                .as_ref()
                .map(lampas_shader::LayoutType::size)
                .or_else(|| {
                    if binding.kind != BindingKind::UniformBuffer {
                        return None;
                    }
                    reflection
                        .constant_buffers
                        .iter()
                        .find(|buffer| {
                            buffer.space == binding.space && buffer.register == binding.register
                        })
                        .map(|buffer| buffer.layout.size())
                });
            BindingContract {
                space: binding.space,
                binding: binding.register,
                kind: binding.kind,
                array: array_from_count(binding.count),
                buffer_size,
            }
        })
        .collect();
    for buffer in &reflection.constant_buffers {
        if bindings.iter().any(|binding| {
            binding.space == buffer.space
                && binding.binding == buffer.register
                && binding.kind == BindingKind::UniformBuffer
        }) {
            continue;
        }
        bindings.push(BindingContract {
            space: buffer.space,
            binding: buffer.register,
            kind: BindingKind::UniformBuffer,
            array: array_from_count(buffer.count),
            buffer_size: Some(buffer.layout.size()),
        });
    }
    sort_bindings(&mut bindings);
    Contract {
        stage: Some(reflection.stage),
        entry_point,
        bindings,
        push_constants: None,
    }
}

fn dxil_entry_points(bytecode: &[u8]) -> Result<Vec<String>, Error> {
    let Some((_, metadata)) = dxil::reflect::dxil_metadata(bytecode)? else {
        return Ok(Vec::new());
    };
    Ok(metadata.entry_points)
}

pub fn dxbc_contract(bytecode: &[u8], expected_stage: ShaderStage) -> Result<Contract, Error> {
    if dxbc::is_container(bytecode) && !dxil::is_dxil_container(bytecode) {
        let reflection = dxbc::reflect::reflection(bytecode)?.ok_or_else(|| {
            Error::Contract("compiled DXBC shader carries no RDEF reflection chunk".to_owned())
        })?;
        if reflection.stage != expected_stage {
            return Err(Error::Contract(format!(
                "compiled shader stage is {}, expected {}",
                reflection.stage.name(),
                expected_stage.name()
            )));
        }
        return Ok(from_dxbc_reflection(&reflection, None));
    }
    if dxil::is_dxil_container(bytecode) {
        let reflection = dxil::reflect::reflection(bytecode)?.ok_or_else(|| {
            Error::Contract("compiled DXIL shader carries no reflection metadata".to_owned())
        })?;
        if reflection.stage != expected_stage {
            return Err(Error::Contract(format!(
                "compiled shader stage is {}, expected {}",
                reflection.stage.name(),
                expected_stage.name()
            )));
        }
        let entries = dxil_entry_points(bytecode)?;
        let entry_point = match entries.len() {
            0 => None,
            1 => Some(entries[0].clone()),
            _ => {
                return Err(Error::Contract(format!(
                    "compiled DXIL shader declares {} entry points; expected one",
                    entries.len()
                )));
            }
        };
        return Ok(from_dxbc_reflection(&reflection, entry_point));
    }
    Err(Error::Contract(
        "compiled shader is neither a DXBC nor a DXIL container".to_owned(),
    ))
}

fn shader_stage_of_kind(kind: u32) -> Option<ShaderStage> {
    Some(match kind {
        0 => ShaderStage::Fragment,
        1 => ShaderStage::Vertex,
        2 => ShaderStage::Geometry,
        3 => ShaderStage::TessellationControl,
        4 => ShaderStage::TessellationEvaluation,
        5 => ShaderStage::Compute,
        7 => ShaderStage::RayGeneration,
        8 => ShaderStage::Intersection,
        9 => ShaderStage::AnyHit,
        10 => ShaderStage::ClosestHit,
        11 => ShaderStage::Miss,
        12 => ShaderStage::Callable,
        13 => ShaderStage::Mesh,
        14 => ShaderStage::Task,
        15 => ShaderStage::Node,
        _ => return None,
    })
}

pub fn dxil_library_contract(bytecode: &[u8]) -> Result<LibraryContract, Error> {
    let library =
        dxil::reflect::library_reflection(bytecode, ShaderStage::Compute)?.ok_or_else(|| {
            Error::Contract("compiled DXIL library carries no RDAT reflection".to_owned())
        })?;
    let mut exports = std::collections::BTreeMap::new();
    for function in &library.functions {
        let Some(stage) = shader_stage_of_kind(function.shader_kind) else {
            continue;
        };
        let name = if function.unmangled_name.is_empty() {
            function.name.clone()
        } else {
            function.unmangled_name.clone()
        };
        let bindings = dxil::reflect::function_bindings(
            &library.resources,
            &library.reflection.bindings,
            function,
        );
        let selected = DxbcReflection {
            stage,
            constant_buffers: library.reflection.constant_buffers.clone(),
            bindings,
            linalg_matrices: Vec::new(),
            shader_model: None,
            entries: Vec::new(),
            features: Vec::new(),
        };
        let contract = from_dxbc_reflection(&selected, Some(name.clone()));
        if exports.insert(name.clone(), contract).is_some() {
            return Err(Error::Contract(format!(
                "compiled DXIL library declares export {name} more than once"
            )));
        }
    }
    Ok(LibraryContract { exports })
}

fn dxbc_profile_kind(stage: ShaderStage) -> Option<&'static str> {
    Some(match stage {
        ShaderStage::Vertex => "vs",
        ShaderStage::Fragment => "ps",
        ShaderStage::Geometry => "gs",
        ShaderStage::TessellationControl => "hs",
        ShaderStage::TessellationEvaluation => "ds",
        ShaderStage::Compute => "cs",
        ShaderStage::Task => "as",
        ShaderStage::Mesh => "ms",
        _ => return None,
    })
}

fn minimum_dxil_version(stage: ShaderStage) -> (u32, u32) {
    match stage {
        ShaderStage::Task | ShaderStage::Mesh => (6, 5),
        _ => (6, 0),
    }
}

pub fn dxbc_profile(bytecode: &[u8], stage: ShaderStage) -> Result<String, Error> {
    let kind = dxbc_profile_kind(stage).ok_or_else(|| {
        Error::Unsupported(format!(
            "the {} stage cannot be compiled to DXBC",
            stage.name()
        ))
    })?;
    let (major, minor) = dxbc::shader_model(bytecode).ok_or_else(|| {
        Error::Contract("captured DXBC shader carries no shader program chunk".to_owned())
    })?;
    Ok(format!("{kind}_{major}_{minor}"))
}

pub fn dxil_profile(bytecode: &[u8], stage: ShaderStage) -> Result<String, Error> {
    let kind = dxbc_profile_kind(stage).ok_or_else(|| {
        Error::Unsupported(format!(
            "the {} stage cannot be compiled as a DXIL pipeline shader",
            stage.name()
        ))
    })?;
    let minimum = minimum_dxil_version(stage);
    if let Some((_, metadata)) = dxil::reflect::dxil_metadata(bytecode)?
        && metadata.shader_model == kind
        && metadata.shader_model_version.0 >= minimum.0
        && (metadata.shader_model_version.0 > minimum.0
            || metadata.shader_model_version.1 >= minimum.1)
    {
        let (major, minor) = metadata.shader_model_version;
        return Ok(format!("{kind}_{major}_{minor}"));
    }
    Ok(format!("{kind}_{}_{}", minimum.0, minimum.1))
}

pub fn dxil_library_profile(bytecode: &[u8]) -> Result<String, Error> {
    if let Some((_, metadata)) = dxil::reflect::dxil_metadata(bytecode)?
        && metadata.shader_model == "lib"
        && metadata.shader_model_version.0 >= 6
        && (metadata.shader_model_version.0 > 6 || metadata.shader_model_version.1 >= 3)
    {
        let (major, minor) = metadata.shader_model_version;
        return Ok(format!("lib_{major}_{minor}"));
    }
    Ok("lib_6_3".to_owned())
}

pub fn msl_contract(
    source: &str,
    function: &str,
    options: &MetalOptions,
) -> Result<Contract, Error> {
    let compile_options = options.shader_compile_options();
    let reflection = lampas_shader::msl::reflection(source, function, &compile_options)?
        .ok_or_else(|| {
            Error::Contract(format!(
                "Metal shader source defines no shader function {function}"
            ))
        })?;
    Ok(from_dxbc_reflection(&reflection, Some(function.to_owned())))
}

pub fn metallib_contract(bytecode: &[u8], function: &str) -> Result<Contract, Error> {
    let reflection = lampas_shader::metallib::reflection(bytecode, function)?.ok_or_else(|| {
        Error::Contract(format!(
            "Metal library carries no reflection for function {function}"
        ))
    })?;
    Ok(from_dxbc_reflection(&reflection, Some(function.to_owned())))
}
