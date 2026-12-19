use std::collections::BTreeMap;

use crate::access::{Binding, BindingAccess};
use crate::error::{Error, Result};

use super::access::analyze;
use super::trace::{
    Container, ResourceModel, dest_temp, emit, immediate, is_declaration, parse_instructions,
    uav_declaration, uav_pointer_operand, used_uav_slots,
};

const OP_IMM_ATOMIC_IADD: u16 = 180;
const OP_DCL_TEMPS: u16 = 104;
const OP_CUSTOMDATA: u16 = 53;
const MAX_UAV_SLOTS: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SiteAccess {
    pub binding: Binding,
    pub access: BindingAccess,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instrumented {
    pub bytecode: Vec<u8>,
    pub sites: Vec<SiteAccess>,
    pub uav_slot: u32,
    pub buffer_bytes: u32,
    pub unresolved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub accesses: Vec<SiteAccess>,
    pub total: u32,
}

fn emit_increment(out: &mut Vec<u32>, slot: u32, model: ResourceModel, scratch: u32, offset: u32) {
    emit(
        out,
        OP_IMM_ATOMIC_IADD,
        0,
        &[
            dest_temp(scratch, 1),
            uav_pointer_operand(slot, model),
            immediate(offset),
            immediate(1),
        ],
    );
}

fn unresolved(code: &[u8]) -> Instrumented {
    Instrumented {
        bytecode: code.to_vec(),
        sites: Vec::new(),
        uav_slot: 0,
        buffer_bytes: 0,
        unresolved: true,
    }
}

pub fn instrument(code: &[u8]) -> Result<Instrumented> {
    instrument_reserved(code, 0)
}

pub fn instrument_reserved(code: &[u8], reserved_uav_slots: u32) -> Result<Instrumented> {
    let mut container = Container::parse(code)?;
    let chunk_index = container
        .chunks
        .iter()
        .position(|(id, _)| id == b"SHEX" || id == b"SHDR")
        .ok_or(Error::DxbcMalformed("missing shader chunk"))?;
    let data = container.chunks[chunk_index].1.clone();
    if !data.len().is_multiple_of(4) {
        return Err(Error::DxbcMalformed("unaligned shader chunk"));
    }
    let mut tokens: Vec<u32> = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    if tokens.len() < 2 {
        return Err(Error::DxbcMalformed("empty shader program"));
    }
    let major = (tokens[0] >> 4) & 0xf;
    let minor = tokens[0] & 0xf;
    if major < 5 {
        return Ok(unresolved(code));
    }
    let model = if major > 5 || (major == 5 && minor >= 1) {
        ResourceModel::FiveOne
    } else {
        ResourceModel::Legacy
    };
    let Some(analysis) = analyze(code) else {
        return Err(Error::DxbcMalformed(
            "shader resource access analysis failed",
        ));
    };
    if !analysis.access.complete {
        return Ok(unresolved(code));
    }
    if analysis.sites.is_empty() {
        return Ok(Instrumented {
            bytecode: code.to_vec(),
            sites: Vec::new(),
            uav_slot: 0,
            buffer_bytes: 0,
            unresolved: false,
        });
    }
    let mut site_accesses: Vec<SiteAccess> = Vec::new();
    let mut instruction_sites: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for site in &analysis.sites {
        let entry = SiteAccess {
            binding: site.binding,
            access: site.access,
        };
        let index = match site_accesses.iter().position(|existing| *existing == entry) {
            Some(index) => index,
            None => {
                site_accesses.push(entry);
                site_accesses.len() - 1
            }
        };
        let list = instruction_sites.entry(site.start).or_default();
        let index = u32::try_from(index)
            .map_err(|_| Error::DxbcUnsupported("shader access site count overflow".to_owned()))?;
        if !list.contains(&index) {
            list.push(index);
        }
    }
    let buffer_bytes = u32::try_from(site_accesses.len())
        .ok()
        .and_then(|count| count.checked_mul(4))
        .ok_or_else(|| Error::DxbcUnsupported("shader access buffer size overflow".to_owned()))?;
    let instructions = parse_instructions(&tokens)?;
    let mut base_temp = 0u32;
    let mut temps_declared = false;
    for instruction in &instructions {
        if instruction.opcode == OP_DCL_TEMPS && instruction.len >= 2 {
            if temps_declared {
                return Err(Error::DxbcMalformed("duplicate temp declaration"));
            }
            temps_declared = true;
            let old = tokens[instruction.start + 1];
            base_temp = old;
            tokens[instruction.start + 1] = old
                .checked_add(1)
                .ok_or(Error::DxbcMalformed("temp register overflow"))?;
        }
    }
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), 1]);
    }
    let used_uavs = used_uav_slots(&tokens, &instructions, model)?;
    let uav_slot = (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used_uavs[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))?;
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    let mut output =
        Vec::with_capacity(tokens.len() + instruction_sites.len() * 4 + new_decls.len());
    output.push(tokens[0]);
    output.push(0);
    let mut inserted = false;
    for instruction in &instructions {
        if !inserted && !is_declaration(instruction.opcode) && instruction.opcode != OP_CUSTOMDATA {
            output.extend_from_slice(&new_decls);
            inserted = true;
        }
        if let Some(sites) = instruction_sites.get(&instruction.start) {
            for &site in sites {
                emit_increment(&mut output, uav_slot, model, base_temp, site * 4);
            }
        }
        output.extend_from_slice(&tokens[instruction.start..instruction.start + instruction.len]);
    }
    if !inserted {
        output.extend_from_slice(&new_decls);
    }
    let total = u32::try_from(output.len())
        .map_err(|_| Error::DxbcUnsupported("shader program is too large".to_owned()))?;
    output[1] = total;
    let mut bytes = Vec::with_capacity(output.len() * 4);
    for word in &output {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    container.chunks[chunk_index].1 = bytes;
    Ok(Instrumented {
        bytecode: container.assemble(),
        sites: site_accesses,
        uav_slot,
        buffer_bytes,
        unresolved: false,
    })
}

pub fn decode(bytes: &[u8], sites: &[SiteAccess]) -> Result<Decoded> {
    let needed = sites
        .len()
        .checked_mul(4)
        .ok_or(Error::DxbcMalformed("shader access buffer size overflow"))?;
    if bytes.len() < needed {
        return Err(Error::DxbcAccessBuffer {
            bytes: bytes.len(),
            needed,
        });
    }
    let mut merged: BTreeMap<Binding, BindingAccess> = BTreeMap::new();
    let mut total = 0u32;
    for (index, site) in sites.iter().enumerate() {
        let offset = index * 4;
        let count = u32::from_le_bytes(
            bytes[offset..offset + 4]
                .try_into()
                .expect("four byte counter"),
        );
        if count == 0 {
            continue;
        }
        total = total.saturating_add(count);
        let entry = merged.entry(site.binding).or_default();
        entry.read |= site.access.read;
        entry.write |= site.access.write;
    }
    let accesses = merged
        .into_iter()
        .map(|(binding, access)| SiteAccess { binding, access })
        .collect();
    Ok(Decoded { accesses, total })
}

#[cfg(test)]
mod tests {
    use crate::access::{Binding, BindingAccess, BindingClass};

    use super::{decode, instrument};

    const PROBE: &[u8] = include_bytes!("../../../../tests/fixtures/d3d11_access_probe.dxbc");
    const PROBE_51: &[u8] = include_bytes!("../../../../tests/fixtures/d3d11_access_probe51.dxbc");

    fn read() -> BindingAccess {
        BindingAccess::from_bools(true, false)
    }

    fn write() -> BindingAccess {
        BindingAccess::from_bools(false, true)
    }

    #[test]
    fn instruments_dxbc_access_sites_and_decodes_counters() {
        let instrumented = instrument(PROBE).expect("instrumented");
        assert!(!instrumented.unresolved);
        assert_eq!(instrumented.uav_slot, 7);
        assert_eq!(instrumented.sites.len(), 7);
        assert_eq!(instrumented.buffer_bytes, 28);
        let count = |class: BindingClass, register: u32| {
            instrumented
                .sites
                .iter()
                .filter(|site| site.binding == Binding::new(class, 0, register))
                .count()
        };
        assert_eq!(count(BindingClass::ConstantBuffer, 0), 1);
        assert_eq!(count(BindingClass::ConstantBuffer, 1), 1);
        assert_eq!(count(BindingClass::ConstantBuffer, 2), 1);
        assert_eq!(count(BindingClass::ShaderResource, 0), 1);
        assert_eq!(count(BindingClass::ShaderResource, 1), 1);
        assert_eq!(count(BindingClass::UnorderedAccess, 0), 1);
        assert_eq!(count(BindingClass::UnorderedAccess, 1), 1);
        let find = |class: BindingClass, register: u32| {
            instrumented
                .sites
                .iter()
                .find(|site| site.binding == Binding::new(class, 0, register))
                .map(|site| site.access)
                .expect("site")
        };
        assert_eq!(find(BindingClass::ConstantBuffer, 0), read());
        assert_eq!(find(BindingClass::ShaderResource, 0), read());
        assert_eq!(find(BindingClass::UnorderedAccess, 0), write());
        assert_eq!(find(BindingClass::UnorderedAccess, 1), write());
        assert!(instrumented.bytecode.len() > PROBE.len());
        let mut counters = vec![0u8; instrumented.sites.len() * 4];
        let flag0 = instrumented
            .sites
            .iter()
            .position(|site| site.binding == Binding::new(BindingClass::ShaderResource, 0, 0))
            .expect("input0 site");
        counters[flag0 * 4..flag0 * 4 + 4].copy_from_slice(&3u32.to_le_bytes());
        let decoded = decode(&counters, &instrumented.sites).expect("decoded");
        assert_eq!(decoded.total, 3);
        assert_eq!(
            decoded.accesses,
            vec![super::SiteAccess {
                binding: Binding::new(BindingClass::ShaderResource, 0, 0),
                access: read(),
            }]
        );
        let tail = instrumented.sites.len() * 4;
        assert!(matches!(
            decode(&counters[..tail - 1], &instrumented.sites),
            Err(crate::Error::DxbcAccessBuffer { .. })
        ));
    }

    #[test]
    fn instruments_shader_model_5_1_resource_bindings() {
        let access = crate::access::dxbc(PROBE_51).expect("static access");
        assert!(access.complete);
        assert_eq!(access.reads.len(), 5);
        assert_eq!(access.writes.len(), 2);
        let instrumented = instrument(PROBE_51).expect("instrumented");
        assert!(!instrumented.unresolved);
        assert_eq!(instrumented.sites.len(), 7);
        assert_eq!(instrumented.uav_slot, 7);
        assert!(instrumented.bytecode.len() > PROBE_51.len());
    }

    #[test]
    fn rejects_shader_models_without_uav_support() {
        let mut tokens = [0x0004_0040, 0, (2u32 << 24) | 104, 1, (1u32 << 24) | 62];
        tokens[1] = tokens.len() as u32;
        let program: Vec<u8> = tokens.iter().flat_map(|word| word.to_le_bytes()).collect();
        let header_size = 32 + 4;
        let mut code = Vec::new();
        code.extend_from_slice(b"DXBC");
        code.extend_from_slice(&[0u8; 24]);
        code.extend_from_slice(&1u32.to_le_bytes());
        code.extend_from_slice(&(header_size as u32).to_le_bytes());
        code.extend_from_slice(b"SHEX");
        code.extend_from_slice(&(program.len() as u32).to_le_bytes());
        code.extend_from_slice(&program);
        let instrumented = instrument(&code).expect("instrumented");
        assert!(instrumented.unresolved);
        assert!(instrumented.sites.is_empty());
        assert_eq!(instrumented.bytecode, code);
    }
}
