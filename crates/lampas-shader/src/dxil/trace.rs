use std::collections::BTreeMap;

use crate::error::{Error, Result};
use crate::trace::{Invocation, MAX_CAPACITY, ScalarKind, TracePoint, TraceStage};

pub const RECORD_BYTES: u32 = 64;
const PAYLOAD_WORD: u32 = 2;
const MAX_UAV_SLOTS: u32 = 8;
const MAX_PAYLOAD_WORDS: u32 = RECORD_BYTES / 4 - PAYLOAD_WORD;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instrumented {
    pub ir: String,
    pub points: Vec<TracePoint>,
    pub uav_slot: u32,
    pub capacity: u32,
    pub buffer_bytes: u64,
    pub counter_offset: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryExport {
    pub name: String,
    pub stage: TraceStage,
}

pub(crate) fn module_start(lines: &[&str]) -> Result<usize> {
    lines
        .iter()
        .position(|line| line.starts_with("target datalayout"))
        .or_else(|| {
            lines
                .iter()
                .position(|line| line.starts_with("target triple"))
        })
        .ok_or(Error::DxilMalformed("missing LLVM IR target section"))
}

pub fn library_exports(ir: &str) -> Result<Vec<LibraryExport>> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let mut exports = Vec::new();
    for node in module.entry_node_ids()? {
        let Some(entry) = module.entry_point_from_node(node)? else {
            continue;
        };
        let Some(stage) = module.entry_stage(&entry)? else {
            continue;
        };
        exports.push(LibraryExport {
            name: entry.export_name,
            stage,
        });
    }
    Ok(exports)
}

pub fn instrument(
    ir: &str,
    invocation: Invocation,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let entry = module
        .entry_node_ids()?
        .into_iter()
        .next()
        .ok_or(Error::DxilMalformed("missing entry point metadata"))?;
    let entry = module
        .entry_point_from_node(entry)?
        .ok_or(Error::DxilMalformed("missing entry point function"))?;
    instrument_module(module, entry, invocation, capacity, reserved_uav_slots)
}

pub fn instrument_library(
    ir: &str,
    export: &str,
    invocation: Invocation,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = module_start(&lines)?;
    let module = ModuleText::parse(&lines[start..])?;
    let entry = module.library_entry(export, invocation.stage())?;
    instrument_module(module, entry, invocation, capacity, reserved_uav_slots)
}

fn instrument_module(
    mut module: ModuleText,
    entry: EntryPoint,
    invocation: Invocation,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::TraceCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    let (major, minor) = module.shader_model();
    let library = module.is_library();
    let entry_node = entry.node;
    let entry_symbol = entry.symbol;
    let resource_node = module
        .entry_node_ids()?
        .into_iter()
        .next()
        .ok_or(Error::DxilMalformed("missing entry point metadata"))?;
    let trace_resource = module.add_trace_uav(resource_node, reserved_uav_slots, library)?;
    module.ensure_shader_flags(entry_node, invocation)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle_lines = module.handle_access(&trace_resource, binding, library, "tr.")?;
    let guard = module.build_guard(entry_node, invocation)?;
    let type_defs = parse_type_defs(&module.body);
    let mut emitter = Emitter {
        points: Vec::new(),
        capacity,
        counter_address: (capacity + 1) * RECORD_BYTES,
        type_defs: &type_defs,
    };
    let preserve_control_flow = invocation.stage() == TraceStage::Task;
    module.transform_function(
        &entry_symbol,
        &handle_lines,
        &guard,
        &mut emitter,
        preserve_control_flow,
    )?;
    let points = emitter.points;
    if !points.is_empty() {
        module.ensure_declaration(
            "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
            "nounwind",
        );
        module.ensure_declaration(
            "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
            "nounwind",
        );
    }
    let ir = module.finish();
    Ok(Instrumented {
        ir,
        points,
        uav_slot: trace_resource.slot,
        capacity,
        buffer_bytes: u64::from(capacity + 2) * u64::from(RECORD_BYTES),
        counter_offset: u64::from(capacity + 1) * u64::from(RECORD_BYTES),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum IrType {
    Void,
    Bool,
    Int(u32),
    Float,
    Double,
    Half,
    Pointer,
    Named(String),
    Vector(Box<IrType>, u64),
    Other,
}

impl IrType {
    pub(crate) fn render(&self) -> String {
        match self {
            Self::Void => "void".to_owned(),
            Self::Bool => "i1".to_owned(),
            Self::Int(width) => format!("i{width}"),
            Self::Float => "float".to_owned(),
            Self::Double => "double".to_owned(),
            Self::Half => "half".to_owned(),
            Self::Pointer => "i8*".to_owned(),
            Self::Named(name) => name.clone(),
            Self::Vector(element, count) => format!("<{count} x {}>", element.render()),
            Self::Other => "i8".to_owned(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Signedness {
    Default,
    Signed,
    Unsigned,
}

#[derive(Clone)]
enum TypeDef {
    Struct(Vec<IrType>),
    Array(IrType, u64),
    Unknown,
}

pub(crate) struct TraceResource {
    pub(crate) slot: u32,
    pub(crate) range_id: u32,
    pub(crate) library_symbol: Option<String>,
}

pub(crate) struct EntryPoint {
    pub(crate) node: u32,
    pub(crate) symbol: String,
    pub(crate) export_name: String,
}

pub(crate) struct ModuleText {
    pub(crate) body: Vec<String>,
    named: Vec<(String, String)>,
    pub(crate) numbered: BTreeMap<u32, String>,
    next_metadata: u32,
    next_attribute: u32,
    new_declarations: Vec<String>,
    new_attributes: Vec<String>,
    new_globals: Vec<String>,
    type_insert: usize,
}

impl ModuleText {
    pub(crate) fn parse(lines: &[&str]) -> Result<Self> {
        let mut body = Vec::new();
        let mut named = Vec::new();
        let mut numbered = BTreeMap::new();
        for line in lines {
            if let Some(rest) = line.strip_prefix('!') {
                if rest.starts_with(|c: char| c.is_ascii_digit()) {
                    let Some(index) = rest.find(" = ") else {
                        return Err(Error::DxilMalformed("numbered metadata definition"));
                    };
                    let id: u32 = rest[..index]
                        .parse()
                        .map_err(|_| Error::DxilMalformed("metadata id"))?;
                    numbered.insert(id, rest[index + 3..].to_owned());
                    continue;
                }
                if let Some(index) = rest.find(" = ") {
                    named.push((rest[..index].to_owned(), rest[index + 3..].to_owned()));
                    continue;
                }
            }
            body.push((*line).to_owned());
        }
        let next_metadata = numbered.keys().next_back().map_or(0, |id| id + 1);
        let mut next_attribute = 0u32;
        for line in &body {
            if let Some(rest) = line.strip_prefix("attributes #")
                && let Some(end) = rest.find(' ')
                && let Ok(id) = rest[..end].parse::<u32>()
            {
                next_attribute = next_attribute.max(id + 1);
            }
        }
        let type_insert = body
            .iter()
            .rposition(|line| line.starts_with("target ") || line.starts_with("source_filename"))
            .map_or(0, |index| index + 1);
        Ok(Self {
            body,
            named,
            numbered,
            next_metadata,
            next_attribute,
            new_declarations: Vec::new(),
            new_attributes: Vec::new(),
            new_globals: Vec::new(),
            type_insert,
        })
    }

    pub(crate) fn add_node(&mut self, value: String) -> u32 {
        let id = self.next_metadata;
        self.next_metadata += 1;
        self.numbered.insert(id, value);
        id
    }

    pub(crate) fn node(&self, id: u32) -> Result<&str> {
        self.numbered
            .get(&id)
            .map(String::as_str)
            .ok_or(Error::DxilMalformed("metadata reference outside table"))
    }

    pub(crate) fn set_node(&mut self, id: u32, value: String) -> Result<()> {
        let slot = self
            .numbered
            .get_mut(&id)
            .ok_or(Error::DxilMalformed("metadata update outside table"))?;
        *slot = value;
        Ok(())
    }

    pub(crate) fn named_value(&self, name: &str) -> Option<&str> {
        self.named
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn set_named(&mut self, name: &str, value: String) {
        if let Some((_, existing)) = self.named.iter_mut().find(|(key, _)| key == name) {
            *existing = value;
        } else {
            self.named.push((name.to_owned(), value));
        }
    }

    pub(crate) fn entry_node_ids(&self) -> Result<Vec<u32>> {
        let value = self
            .named_value("dx.entryPoints")
            .ok_or(Error::DxilMalformed("missing dx.entryPoints metadata"))?;
        let entries = tuple_operands(value)?;
        let mut nodes = Vec::with_capacity(entries.len());
        for token in &entries {
            nodes.push(
                reference_id(token)
                    .ok_or(Error::DxilMalformed("missing entry point metadata node"))?,
            );
        }
        Ok(nodes)
    }

    pub(crate) fn entry_point_from_node(&self, node: u32) -> Result<Option<EntryPoint>> {
        let fields = self.entry_fields(node)?;
        let function = fields.first().map(String::as_str).unwrap_or("null").trim();
        if function == "null" {
            return Ok(None);
        }
        let symbol = function_symbol(function)
            .ok_or(Error::DxilMalformed("entry point has no function symbol"))?;
        let export_name = fields
            .get(1)
            .and_then(|token| metadata_string(token))
            .map(entry_export_name)
            .unwrap_or_default();
        Ok(Some(EntryPoint {
            node,
            symbol,
            export_name,
        }))
    }

    pub(crate) fn entry_stage(&self, entry: &EntryPoint) -> Result<Option<TraceStage>> {
        let fields = self.entry_fields(entry.node)?;
        if let Some(properties) = fields.get(4).and_then(|token| reference_id(token)) {
            let operands = tuple_operands(self.node(properties)?)?;
            let mut index = 0;
            while index + 1 < operands.len() {
                let Some(tag) = parse_tagged_u32(&operands[index]) else {
                    index += 1;
                    continue;
                };
                if tag == 8 {
                    let kind = parse_tagged_u32(&operands[index + 1])
                        .ok_or(Error::DxilMalformed("shader kind value"))?;
                    return Ok(shader_kind_stage(kind));
                }
                index += 2;
            }
        }
        Ok(match self.profile_name().as_deref() {
            Some("ps") => Some(TraceStage::Fragment),
            Some("vs") => Some(TraceStage::Vertex),
            Some("gs") => Some(TraceStage::Geometry),
            Some("hs") => Some(TraceStage::TessellationControl),
            Some("ds") => Some(TraceStage::TessellationEvaluation),
            Some("cs") => Some(TraceStage::Compute),
            Some("ms") => Some(TraceStage::Mesh),
            Some("as") => Some(TraceStage::Task),
            _ => None,
        })
    }

    pub(crate) fn library_entry(&self, export: &str, stage: TraceStage) -> Result<EntryPoint> {
        let mut mismatch = None;
        let mut seen = Vec::new();
        for node in self.entry_node_ids()? {
            let Some(entry) = self.entry_point_from_node(node)? else {
                continue;
            };
            seen.push(entry.export_name.clone());
            if entry.export_name != export {
                continue;
            }
            match self.entry_stage(&entry)? {
                Some(actual) if actual == stage => return Ok(entry),
                Some(actual) => mismatch = Some(actual),
                None => mismatch = None,
            }
        }
        if let Some(actual) = mismatch {
            return Err(Error::DxilUnsupported(format!(
                "export {export:?} is a {} shader, not {}",
                actual.name(),
                stage.name()
            )));
        }
        Err(Error::DxilUnsupported(format!(
            "DXIL library has no export {export:?} for {} (available: {})",
            stage.name(),
            seen.join(", ")
        )))
    }

    pub(crate) fn entry_fields(&self, node: u32) -> Result<Vec<String>> {
        tuple_operands(self.node(node)?)
    }

    pub(crate) fn set_entry_field(&mut self, node: u32, field: usize, value: String) -> Result<()> {
        let mut fields = self.entry_fields(node)?;
        if fields.len() <= field {
            fields.resize(field + 1, "null".to_owned());
        }
        fields[field] = value;
        self.set_node(node, tuple(&fields))
    }

    pub(crate) fn ensure_type(&mut self, definition: &str) {
        let name = definition.split(" = ").next().unwrap_or(definition);
        if self.body.iter().any(|line| {
            line.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(" = type "))
        }) {
            return;
        }
        self.body.insert(self.type_insert, definition.to_owned());
        self.type_insert += 1;
    }

    pub(crate) fn attribute_group(&mut self, attributes: &str) -> u32 {
        let expected = format!("{{ {attributes} }}");
        for line in &self.body {
            if let Some(rest) = line.strip_prefix("attributes #")
                && let Some(end) = rest.find(' ')
                && let Ok(id) = rest[..end].parse::<u32>()
                && let Some(open) = line.find("{ ")
                && let Some(close) = line.rfind(" }")
                && line[open..close + 2] == expected[..]
            {
                return id;
            }
        }
        for line in &self.new_attributes {
            if let Some(rest) = line.strip_prefix("attributes #")
                && let Some(end) = rest.find(' ')
                && let Ok(id) = rest[..end].parse::<u32>()
                && let Some(open) = line.find("{ ")
                && let Some(close) = line.rfind(" }")
                && line[open..close + 2] == expected[..]
            {
                return id;
            }
        }
        let id = self.next_attribute;
        self.next_attribute += 1;
        self.new_attributes
            .push(format!("attributes #{id} = {expected}"));
        id
    }

    pub(crate) fn ensure_declaration(&mut self, prototype: &str, attributes: &str) {
        let Some(symbol) = declaration_symbol(prototype) else {
            return;
        };
        let needle = format!("@{symbol}(");
        if self
            .body
            .iter()
            .any(|line| line.starts_with("declare ") && line.contains(&needle))
            || self
                .new_declarations
                .iter()
                .any(|line| line.contains(&needle))
        {
            return;
        }
        let group = self.attribute_group(attributes);
        self.new_declarations.push(format!("{prototype} #{group}"));
    }

    pub(crate) fn signature_elements(
        &self,
        entry_node: u32,
        list: usize,
    ) -> Result<(Option<u32>, Vec<SignatureElement>)> {
        let fields = self.entry_fields(entry_node)?;
        let signature = fields.get(2).and_then(|token| reference_id(token));
        let Some(signature_id) = signature else {
            return Ok((None, Vec::new()));
        };
        let signature_fields = tuple_operands(self.node(signature_id)?)?;
        let input_list = signature_fields
            .get(list)
            .and_then(|token| reference_id(token));
        let Some(list_id) = input_list else {
            return Ok((Some(signature_id), Vec::new()));
        };
        let mut elements = Vec::new();
        for token in tuple_operands(self.node(list_id)?)? {
            let Some(element_id) = reference_id(&token) else {
                continue;
            };
            let element_fields = tuple_operands(self.node(element_id)?)?;
            let sig_id = element_fields
                .first()
                .and_then(|token| parse_tagged_u32(token))
                .ok_or(Error::DxilMalformed("signature element id"))?;
            let name = element_fields
                .get(1)
                .and_then(|token| metadata_string(token))
                .ok_or(Error::DxilMalformed("signature element name"))?
                .to_owned();
            elements.push(SignatureElement {
                sig_id,
                name,
                node: element_id,
                fields: element_fields,
            });
        }
        Ok((Some(signature_id), elements))
    }

    pub(crate) fn ensure_signature_element(
        &mut self,
        entry_node: u32,
        semantic: &str,
        template: &[&str],
        required_mask: u32,
    ) -> Result<u32> {
        let (signature_id, elements) = self.signature_elements(entry_node, 0)?;
        if let Some(element) = elements.iter().find(|element| element.name == semantic) {
            let sig_id = element.sig_id;
            let usage_token = element
                .fields
                .get(10)
                .cloned()
                .unwrap_or_else(|| "null".to_owned());
            if usage_token == "null" {
                let usage = self.add_node(format!("!{{i32 3, i32 {required_mask}}}"));
                let mut fields = element.fields.clone();
                while fields.len() < 11 {
                    fields.push("null".to_owned());
                }
                fields[10] = format!("!{usage}");
                self.set_node(element.node, tuple(&fields))?;
            } else if let Some(usage_id) = reference_id(&usage_token) {
                let usage_fields = tuple_operands(self.node(usage_id)?)?;
                let first = usage_fields
                    .first()
                    .and_then(|token| parse_tagged_u32(token))
                    .unwrap_or(3);
                let mask = usage_fields
                    .get(1)
                    .and_then(|token| parse_tagged_u32(token))
                    .unwrap_or(required_mask)
                    | required_mask;
                self.set_node(usage_id, format!("!{{i32 {first}, i32 {mask}}}"))?;
            }
            return Ok(sig_id);
        }
        let used_rows = elements
            .iter()
            .filter_map(|element| {
                let rows = element
                    .fields
                    .get(6)
                    .and_then(|token| parse_tagged_u32(token))?;
                let start = element
                    .fields
                    .get(8)
                    .and_then(|token| parse_tagged_u32(token))?;
                Some(start + rows.max(1))
            })
            .max()
            .unwrap_or(0);
        if used_rows >= 32 {
            return Err(Error::DxilUnsupported(
                "shader input signature has no free row for tracing".to_owned(),
            ));
        }
        let sig_id = elements.len() as u32;
        let shared = if let Some(first) = elements.first() {
            match first.fields.get(4).and_then(|token| reference_id(token)) {
                Some(id) => id,
                None => self.add_node("!{i32 0}".to_owned()),
            }
        } else {
            self.add_node("!{i32 0}".to_owned())
        };
        let usage = self.add_node(format!("!{{i32 3, i32 {required_mask}}}"));
        let fields = template
            .iter()
            .map(|token| {
                token
                    .replace("{id}", &sig_id.to_string())
                    .replace("{shared}", &shared.to_string())
                    .replace("{usage}", &usage.to_string())
                    .replace("{row}", &used_rows.to_string())
            })
            .collect::<Vec<_>>();
        let element_id = self.add_node(tuple(&fields));
        let signature_id = match signature_id {
            Some(id) => id,
            None => {
                let list = self.add_node(format!("!{{!{element_id}}}"));
                let signature = self.add_node(tuple(&[
                    format!("!{list}"),
                    "null".to_owned(),
                    "null".to_owned(),
                ]));
                self.set_entry_field(entry_node, 2, format!("!{signature}"))?;
                return Ok(sig_id);
            }
        };
        let mut signature_fields = tuple_operands(self.node(signature_id)?)?;
        while signature_fields.len() < 3 {
            signature_fields.push("null".to_owned());
        }
        let input_list = match reference_id(&signature_fields[0]) {
            Some(list) => list,
            None => {
                let list = self.add_node(format!("!{{!{element_id}}}"));
                signature_fields[0] = format!("!{list}");
                self.set_node(signature_id, tuple(&signature_fields))?;
                return Ok(sig_id);
            }
        };
        let mut list_fields = tuple_operands(self.node(input_list)?)?;
        list_fields.push(format!("!{element_id}"));
        self.set_node(input_list, tuple(&list_fields))?;
        Ok(sig_id)
    }

    pub(crate) fn profile_name(&self) -> Option<String> {
        let model = self.named_value("dx.shaderModel")?;
        let mut operands = tuple_operands(model).ok()?;
        if operands.len() < 3
            && let Some(id) = operands.first().and_then(|token| reference_id(token))
        {
            operands = tuple_operands(self.node(id).ok()?).ok()?;
        }
        operands
            .first()
            .and_then(|token| metadata_string(token))
            .map(str::to_owned)
    }

    pub(crate) fn is_library(&self) -> bool {
        self.profile_name().as_deref() == Some("lib")
    }

    pub(crate) fn add_trace_uav(
        &mut self,
        entry_node: u32,
        reserved_uav_slots: u32,
        library: bool,
    ) -> Result<TraceResource> {
        let (major, minor) = self.shader_model();
        let binding = major > 6 || (major == 6 && minor >= 6);
        let resource_id = if library {
            match self.named_value("dx.resources") {
                Some(resources) => {
                    let entries = tuple_operands(resources)?;
                    entries
                        .first()
                        .and_then(|token| reference_id(token))
                        .ok_or(Error::DxilMalformed("DXIL library has no resource table"))?
                }
                None => {
                    let id = self.add_node("!{null, null, null, null}".to_owned());
                    for node in self.entry_node_ids()? {
                        let fields = self.entry_fields(node)?;
                        if fields.first().is_some_and(|field| field.trim() == "null") {
                            self.set_entry_field(node, 3, format!("!{id}"))?;
                            break;
                        }
                    }
                    self.set_named("dx.resources", format!("!{{!{id}}}"));
                    id
                }
            }
        } else {
            let fields = self.entry_fields(entry_node)?;
            match fields.get(3).and_then(|token| reference_id(token)) {
                Some(id) => id,
                None => {
                    let id = self.add_node("!{null, null, null, null}".to_owned());
                    self.set_entry_field(entry_node, 3, format!("!{id}"))?;
                    id
                }
            }
        };
        let mut resource_fields = tuple_operands(self.node(resource_id)?)?;
        while resource_fields.len() < 4 {
            resource_fields.push("null".to_owned());
        }
        let list_id = reference_id(&resource_fields[1]);
        let records = match list_id {
            Some(id) => tuple_operands(self.node(id)?)?
                .iter()
                .filter_map(|token| reference_id(token))
                .collect::<Vec<_>>(),
            None => Vec::new(),
        };
        let mut used = [false; MAX_UAV_SLOTS as usize];
        for record in &records {
            let record_fields = tuple_operands(self.node(*record)?)?;
            let space = record_fields
                .get(3)
                .and_then(|token| parse_tagged_u32(token))
                .unwrap_or(0);
            let lower = record_fields
                .get(4)
                .and_then(|token| parse_tagged_u32(token))
                .unwrap_or(0);
            let count = record_fields
                .get(5)
                .and_then(|token| parse_tagged_u32(token))
                .unwrap_or(1)
                .max(1);
            if space == 0 {
                for register in lower..lower.saturating_add(count) {
                    if register < MAX_UAV_SLOTS {
                        used[register as usize] = true;
                    }
                }
            }
        }
        let slot = (0..MAX_UAV_SLOTS)
            .rev()
            .find(|slot| !used[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
            .ok_or_else(|| {
                Error::DxilUnsupported("shader uses every UAV register slot".to_owned())
            })?;
        let range_id = records.len() as u32;
        let library_symbol = library.then(|| {
            let symbol = "@lampas.trace".to_owned();
            if binding {
                self.new_globals
                    .push("@lampas.trace = external constant %dx.types.Handle, align 4".to_owned());
            } else {
                self.new_globals.push(
                    "@lampas.trace = external constant %struct.RWByteAddressBuffer, align 4"
                        .to_owned(),
                );
            }
            symbol
        });
        let type_pointer = match (&library_symbol, binding) {
            (Some(_), true) => {
                "%struct.RWByteAddressBuffer* bitcast (%dx.types.Handle* @lampas.trace to %struct.RWByteAddressBuffer*)"
                    .to_owned()
            }
            (Some(_), false) => "%struct.RWByteAddressBuffer* @lampas.trace".to_owned(),
            (None, _) => "%struct.RWByteAddressBuffer* undef".to_owned(),
        };
        let record_id = self.add_node(format!(
            "!{{i32 {range_id}, {type_pointer}, !\"\", i32 0, i32 {slot}, i32 1, i32 11, i1 false, i1 false, i1 false, null}}"
        ));
        match list_id {
            Some(id) => {
                let mut tokens = tuple_operands(self.node(id)?)?;
                tokens.push(format!("!{record_id}"));
                self.set_node(id, tuple(&tokens))?;
            }
            None => {
                let id = self.add_node(format!("!{{!{record_id}}}"));
                resource_fields[1] = format!("!{id}");
                self.set_node(resource_id, tuple(&resource_fields))?;
            }
        }
        self.set_named("dx.resources", format!("!{{!{resource_id}}}"));
        Ok(TraceResource {
            slot,
            range_id,
            library_symbol,
        })
    }

    pub(crate) fn handle_access(
        &mut self,
        resource: &TraceResource,
        binding: bool,
        library: bool,
        prefix: &str,
    ) -> Result<Vec<String>> {
        let mut lines = Vec::new();
        if library {
            let symbol = resource
                .library_symbol
                .as_deref()
                .ok_or(Error::DxilMalformed(
                    "DXIL library trace resource has no handle global",
                ))?;
            if binding {
                self.ensure_type("%dx.types.ResourceProperties = type { i32, i32 }");
                self.ensure_declaration(
                    "declare %dx.types.Handle @dx.op.createHandleForLib.dx.types.Handle(i32, %dx.types.Handle)",
                    "nounwind readonly",
                );
                self.ensure_declaration(
                    "declare %dx.types.Handle @dx.op.annotateHandle(i32, %dx.types.Handle, %dx.types.ResourceProperties)",
                    "nounwind readnone",
                );
                lines.push(format!(
                    "  %tr.raw = load %dx.types.Handle, %dx.types.Handle* {symbol}, align 4"
                ));
                lines.push(
                    "  %tr.lib = call %dx.types.Handle @dx.op.createHandleForLib.dx.types.Handle(i32 160, %dx.types.Handle %tr.raw)"
                        .to_owned(),
                );
                lines.push(
                    "  %tr.h = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %tr.lib, %dx.types.ResourceProperties { i32 4107, i32 0 })"
                        .to_owned(),
                );
            } else {
                self.ensure_declaration(
                    "declare %dx.types.Handle @dx.op.createHandleForLib.struct.RWByteAddressBuffer(i32, %struct.RWByteAddressBuffer)",
                    "nounwind readonly",
                );
                lines.push(format!(
                    "  %tr.raw = load %struct.RWByteAddressBuffer, %struct.RWByteAddressBuffer* {symbol}, align 4"
                ));
                lines.push(
                    "  %tr.h = call %dx.types.Handle @dx.op.createHandleForLib.struct.RWByteAddressBuffer(i32 160, %struct.RWByteAddressBuffer %tr.raw)"
                        .to_owned(),
                );
            }
        } else if binding {
            self.ensure_type("%dx.types.ResBind = type { i32, i32, i32, i8 }");
            self.ensure_type("%dx.types.ResourceProperties = type { i32, i32 }");
            self.ensure_declaration(
                "declare %dx.types.Handle @dx.op.createHandleFromBinding(i32, %dx.types.ResBind, i32, i1)",
                "nounwind readnone",
            );
            self.ensure_declaration(
                "declare %dx.types.Handle @dx.op.annotateHandle(i32, %dx.types.Handle, %dx.types.ResourceProperties)",
                "nounwind readnone",
            );
            lines.push(format!(
                "  %tr.raw = call %dx.types.Handle @dx.op.createHandleFromBinding(i32 217, %dx.types.ResBind {{ i32 {slot}, i32 {slot}, i32 0, i8 1 }}, i32 {slot}, i1 false)",
                slot = resource.slot
            ));
            lines.push(
                "  %tr.h = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %tr.raw, %dx.types.ResourceProperties { i32 4107, i32 0 })"
                    .to_owned(),
            );
        } else {
            self.ensure_declaration(
                "declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1)",
                "nounwind readonly",
            );
            lines.push(format!(
                "  %tr.h = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 1, i32 {}, i32 {}, i1 false)",
                resource.range_id, resource.slot
            ));
        }
        for line in &mut lines {
            *line = line.replace("%tr.", &format!("%{prefix}"));
        }
        Ok(lines)
    }

    pub(crate) fn shader_model(&self) -> (u32, u32) {
        let Some(model) = self.named_value("dx.shaderModel") else {
            return (6, 0);
        };
        let mut operands = match tuple_operands(model) {
            Ok(operands) => operands,
            Err(_) => return (6, 0),
        };
        if operands.len() < 3
            && let Some(id) = operands.first().and_then(|token| reference_id(token))
            && let Ok(node) = self.node(id)
            && let Ok(fields) = tuple_operands(node)
        {
            operands = fields;
        }
        let major = operands
            .get(1)
            .and_then(|token| parse_tagged_u32(token))
            .unwrap_or(6);
        let minor = operands
            .get(2)
            .and_then(|token| parse_tagged_u32(token))
            .unwrap_or(0);
        (major, minor)
    }

    pub(crate) fn ensure_shader_flags(
        &mut self,
        entry_node: u32,
        invocation: Invocation,
    ) -> Result<()> {
        let mut required = 1u64 << 4;
        if matches!(
            invocation,
            Invocation::Vertex { .. }
                | Invocation::Geometry { .. }
                | Invocation::TessellationControl { .. }
                | Invocation::TessellationEvaluation { .. }
        ) {
            required |= 1u64 << 16;
        }
        let (major, minor) = self.shader_model();
        if major > 6 || (major == 6 && minor >= 7) {
            required |= 1u64 << 33;
        }
        self.ensure_entry_flags(entry_node, required)?;
        if self.is_library() {
            for node in self.entry_node_ids()? {
                let fields = self.entry_fields(node)?;
                if fields.first().is_some_and(|field| field.trim() == "null") {
                    self.ensure_entry_flags(node, required)?;
                    break;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn ensure_entry_flags(&mut self, entry_node: u32, required: u64) -> Result<()> {
        let fields = self.entry_fields(entry_node)?;
        let properties = fields.get(4).cloned().unwrap_or_else(|| "null".to_owned());
        if properties == "null" {
            let node = self.add_node(format!("!{{i32 0, i64 {required}}}"));
            self.set_entry_field(entry_node, 4, format!("!{node}"))?;
            return Ok(());
        }
        let Some(node) = reference_id(&properties) else {
            return Err(Error::DxilMalformed("entry point properties node"));
        };
        let mut operands = tuple_operands(self.node(node)?)?;
        let mut found = false;
        let mut index = 0;
        while index + 1 < operands.len() {
            let tag = parse_tagged_u32(&operands[index]).unwrap_or(u32::MAX);
            if tag == 0 {
                let value = operands[index + 1]
                    .strip_prefix("i64 ")
                    .and_then(|text| text.parse::<u64>().ok())
                    .ok_or(Error::DxilMalformed("shader flags value"))?;
                operands[index + 1] = format!("i64 {}", value | required);
                found = true;
                break;
            }
            index += 2;
        }
        if !found {
            operands.insert(0, format!("i64 {required}"));
            operands.insert(0, "i32 0".to_owned());
        }
        self.set_node(node, tuple(&operands))?;
        Ok(())
    }

    pub(crate) fn build_guard(
        &mut self,
        entry_node: u32,
        invocation: Invocation,
    ) -> Result<Vec<String>> {
        let mut lines = Vec::new();
        let mut conditions = Vec::new();
        match invocation {
            Invocation::Object { .. } | Invocation::Tile { .. } => {
                return Err(Error::DxilUnsupported(format!(
                    "stage {} cannot be traced through DXIL",
                    invocation.stage().name()
                )));
            }
            Invocation::Compute { x, y, z }
            | Invocation::Task { x, y, z }
            | Invocation::Mesh { x, y, z } => {
                self.ensure_declaration(
                    "declare i32 @dx.op.threadId.i32(i32, i32)",
                    "nounwind readnone",
                );
                lines.push("  %tr.tx = call i32 @dx.op.threadId.i32(i32 93, i32 0)".to_owned());
                lines.push("  %tr.ty = call i32 @dx.op.threadId.i32(i32 93, i32 1)".to_owned());
                lines.push("  %tr.tz = call i32 @dx.op.threadId.i32(i32 93, i32 2)".to_owned());
                for (index, (register, target)) in [("%tr.tx", x), ("%tr.ty", y), ("%tr.tz", z)]
                    .into_iter()
                    .enumerate()
                {
                    let name = format!("%tr.c{index}");
                    lines.push(format!("  {name} = icmp eq i32 {register}, {target}"));
                    conditions.push(name);
                }
            }
            Invocation::Fragment { x, y } => {
                self.ensure_declaration(
                    "declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32)",
                    "nounwind readnone",
                );
                let sig = self.ensure_signature_element(
                    entry_node,
                    "SV_Position",
                    &[
                        "i32 {id}",
                        "!\"SV_Position\"",
                        "i8 9",
                        "i8 3",
                        "!{shared}",
                        "i8 4",
                        "i32 1",
                        "i8 4",
                        "i8 {row}",
                        "i8 0",
                        "!{usage}",
                    ],
                    3,
                )?;
                lines.push(format!(
                    "  %tr.px = call float @dx.op.loadInput.f32(i32 4, i32 {sig}, i32 0, i8 0, i32 undef)"
                ));
                lines.push(format!(
                    "  %tr.py = call float @dx.op.loadInput.f32(i32 4, i32 {sig}, i32 0, i8 1, i32 undef)"
                ));
                let x0 = float_literal(x as f32);
                let x1 = float_literal(x as f32 + 1.0);
                let y0 = float_literal(y as f32);
                let y1 = float_literal(y as f32 + 1.0);
                lines.push(format!("  %tr.c0 = fcmp oge float %tr.px, {x0}"));
                lines.push(format!("  %tr.c1 = fcmp olt float %tr.px, {x1}"));
                lines.push(format!("  %tr.c2 = fcmp oge float %tr.py, {y0}"));
                lines.push(format!("  %tr.c3 = fcmp olt float %tr.py, {y1}"));
                conditions.extend(["%tr.c0", "%tr.c1", "%tr.c2", "%tr.c3"].map(str::to_owned));
            }
            Invocation::Vertex { vertex, instance } => {
                self.ensure_declaration(
                    "declare i32 @dx.op.loadInput.i32(i32, i32, i32, i8, i32)",
                    "nounwind readnone",
                );
                let vertex_sig = self.ensure_signature_element(
                    entry_node,
                    "SV_VertexID",
                    &[
                        "i32 {id}",
                        "!\"SV_VertexID\"",
                        "i8 5",
                        "i8 1",
                        "!{shared}",
                        "i8 0",
                        "i32 1",
                        "i8 1",
                        "i8 {row}",
                        "i8 0",
                        "!{usage}",
                    ],
                    1,
                )?;
                let instance_sig = self.ensure_signature_element(
                    entry_node,
                    "SV_InstanceID",
                    &[
                        "i32 {id}",
                        "!\"SV_InstanceID\"",
                        "i8 5",
                        "i8 2",
                        "!{shared}",
                        "i8 0",
                        "i32 1",
                        "i8 1",
                        "i8 {row}",
                        "i8 0",
                        "!{usage}",
                    ],
                    1,
                )?;
                lines.push(format!(
                    "  %tr.vid = call i32 @dx.op.loadInput.i32(i32 4, i32 {vertex_sig}, i32 0, i8 0, i32 undef)"
                ));
                lines.push(format!(
                    "  %tr.iid = call i32 @dx.op.loadInput.i32(i32 4, i32 {instance_sig}, i32 0, i8 0, i32 undef)"
                ));
                lines.push(format!("  %tr.c0 = icmp eq i32 %tr.vid, {vertex}"));
                lines.push(format!("  %tr.c1 = icmp eq i32 %tr.iid, {instance}"));
                conditions.extend(["%tr.c0", "%tr.c1"].map(str::to_owned));
            }
            Invocation::Geometry {
                primitive,
                invocation,
            } => {
                self.ensure_declaration(
                    "declare i32 @dx.op.primitiveID.i32(i32)",
                    "nounwind readnone",
                );
                self.ensure_declaration(
                    "declare i32 @dx.op.gsInstanceID.i32(i32)",
                    "nounwind readnone",
                );
                lines.push("  %tr.pid = call i32 @dx.op.primitiveID.i32(i32 108)".to_owned());
                lines.push("  %tr.gid = call i32 @dx.op.gsInstanceID.i32(i32 100)".to_owned());
                lines.push(format!("  %tr.c0 = icmp eq i32 %tr.pid, {primitive}"));
                lines.push(format!("  %tr.c1 = icmp eq i32 %tr.gid, {invocation}"));
                conditions.extend(["%tr.c0", "%tr.c1"].map(str::to_owned));
            }
            Invocation::TessellationControl { patch, vertex } => {
                self.ensure_declaration(
                    "declare i32 @dx.op.primitiveID.i32(i32)",
                    "nounwind readnone",
                );
                self.ensure_declaration(
                    "declare i32 @dx.op.outputControlPointID.i32(i32)",
                    "nounwind readnone",
                );
                lines.push("  %tr.pid = call i32 @dx.op.primitiveID.i32(i32 108)".to_owned());
                lines.push(
                    "  %tr.cid = call i32 @dx.op.outputControlPointID.i32(i32 107)".to_owned(),
                );
                lines.push(format!("  %tr.c0 = icmp eq i32 %tr.pid, {patch}"));
                lines.push(format!("  %tr.c1 = icmp eq i32 %tr.cid, {vertex}"));
                conditions.extend(["%tr.c0", "%tr.c1"].map(str::to_owned));
            }
            Invocation::TessellationEvaluation { patch, coord } => {
                self.ensure_declaration(
                    "declare i32 @dx.op.primitiveID.i32(i32)",
                    "nounwind readnone",
                );
                self.ensure_declaration(
                    "declare float @dx.op.domainLocation.f32(i32, i8)",
                    "nounwind readnone",
                );
                lines.push("  %tr.pid = call i32 @dx.op.primitiveID.i32(i32 108)".to_owned());
                lines.push(format!("  %tr.c0 = icmp eq i32 %tr.pid, {patch}"));
                conditions.push("%tr.c0".to_owned());
                for (component, target) in coord.into_iter().enumerate() {
                    lines.push(format!(
                        "  %tr.d{component} = call float @dx.op.domainLocation.f32(i32 105, i8 {component})"
                    ));
                    let lower = float_literal(target - 1.0e-6f32);
                    let upper = float_literal(target + 1.0e-6f32);
                    let low_compare = format!("%tr.cl{component}");
                    let high_compare = format!("%tr.ch{component}");
                    let match_name = format!("%tr.cm{component}");
                    lines.push(format!(
                        "  {low_compare} = fcmp oge float %tr.d{component}, {lower}"
                    ));
                    lines.push(format!(
                        "  {high_compare} = fcmp ole float %tr.d{component}, {upper}"
                    ));
                    lines.push(format!(
                        "  {match_name} = and i1 {low_compare}, {high_compare}"
                    ));
                    conditions.push(match_name);
                }
            }
            Invocation::Ray { x, y, z, .. } => {
                self.ensure_declaration(
                    "declare i32 @dx.op.dispatchRaysIndex.i32(i32, i8)",
                    "nounwind readnone",
                );
                for (component, target) in [x, y, z].into_iter().enumerate() {
                    lines.push(format!(
                        "  %tr.r{component} = call i32 @dx.op.dispatchRaysIndex.i32(i32 145, i8 {component})"
                    ));
                    let name = format!("%tr.c{component}");
                    lines.push(format!("  {name} = icmp eq i32 %tr.r{component}, {target}"));
                    conditions.push(name);
                }
            }
        }
        let mut current = conditions
            .first()
            .cloned()
            .ok_or(Error::DxilMalformed("invocation guard has no condition"))?;
        for (index, condition) in conditions.iter().enumerate().skip(1) {
            let name = if index + 1 == conditions.len() {
                "%tr.m".to_owned()
            } else {
                format!("%tr.m{index}")
            };
            lines.push(format!("  {name} = and i1 {current}, {condition}"));
            current = name;
        }
        if conditions.len() == 1 {
            lines.push(format!("  %tr.m = and i1 {current}, {current}"));
        }
        for line in &mut lines {
            *line = line.replace("%tr.", "%tr.g");
        }
        Ok(lines)
    }

    fn transform_function(
        &mut self,
        symbol: &str,
        handle: &[String],
        guard: &[String],
        emitter: &mut Emitter<'_>,
        preserve_control_flow: bool,
    ) -> Result<()> {
        let start = self
            .body
            .iter()
            .position(|line| {
                line.starts_with("define ")
                    && function_definition_symbol(line).is_some_and(|name| name == symbol)
            })
            .ok_or_else(|| {
                Error::DxilUnsupported(format!("entry function @{symbol} has no definition"))
            })?;
        if !self.body[start].starts_with("define void ") {
            return Err(Error::DxilUnsupported(
                "DXIL entry function must return void".to_owned(),
            ));
        }
        let end = self.body[start + 1..]
            .iter()
            .position(|line| line.trim() == "}")
            .map(|offset| start + 1 + offset)
            .ok_or(Error::DxilMalformed("unterminated function definition"))?;
        let original: Vec<String> = self.body[start + 1..end].to_vec();
        let mut body = Vec::new();
        let mut code = Vec::new();
        for line in original {
            let trimmed = line.trim_start();
            if trimmed.starts_with('%')
                && trimmed
                    .split_once(" = ")
                    .is_some_and(|(_, rest)| rest.starts_with("alloca "))
            {
                body.push(line);
            } else {
                code.push(line);
            }
        }
        body.extend(handle.iter().cloned());
        body.extend(guard.iter().cloned());
        if preserve_control_flow {
            let mut trace_blocks = 0u32;
            let mut pending = Vec::new();
            let mut block_label = Some("0".to_owned());
            let mut split_predecessors = Vec::new();
            for line in code {
                let trimmed = line.trim_start();
                if let Some(number) = label_comment_number(trimmed) {
                    body.push(line);
                    block_label = Some(number.to_string());
                    continue;
                }
                if is_terminator(trimmed) {
                    if !pending.is_empty() {
                        let label = append_trace_block(
                            &mut body,
                            std::mem::take(&mut pending),
                            &mut trace_blocks,
                        );
                        if let Some(old) = &block_label {
                            split_predecessors.push((old.clone(), label));
                        }
                    }
                    body.push(line);
                    continue;
                }
                body.push(line.clone());
                if let Some(code) = emitter.instruction(&line) {
                    pending.extend(code);
                }
            }
            if !pending.is_empty() {
                let label = append_trace_block(&mut body, pending, &mut trace_blocks);
                if let Some(old) = block_label {
                    split_predecessors.push((old, label));
                }
            }
            for line in &mut body {
                let trimmed = line.trim_start();
                if trimmed.starts_with('%')
                    && trimmed
                        .split_once(" = ")
                        .is_some_and(|(_, rest)| rest.starts_with("phi "))
                {
                    for (old, new) in &split_predecessors {
                        *line = line
                            .replace(&format!(", %{old} ]"), &format!(", {new} ]"))
                            .replace(&format!(", %{old}]"), &format!(", {new}]"));
                    }
                }
            }
        } else {
            body.push("  br i1 %tr.gm, label %tr.body, label %tr.reject".to_owned());
            body.push("tr.reject:".to_owned());
            body.push("  ret void".to_owned());
            body.push("tr.body:".to_owned());
            let mut phi_code = Vec::new();
            for line in code {
                let is_phi = line.trim_start().starts_with('%')
                    && line
                        .split_once(" = ")
                        .is_some_and(|(_, rest)| rest.starts_with("phi "));
                if is_phi {
                    let fixed = line
                        .replace(", %0 ]", ", %tr.body ]")
                        .replace(", %0]", ", %tr.body]");
                    body.push(fixed);
                    if let Some(code) = emitter.instruction(&line) {
                        phi_code.extend(code);
                    }
                    continue;
                }
                if !phi_code.is_empty() {
                    body.append(&mut phi_code);
                }
                body.push(line.clone());
                if let Some(code) = emitter.instruction(&line) {
                    body.extend(code);
                }
            }
            if !phi_code.is_empty() {
                body.append(&mut phi_code);
            }
        }
        let mut mapping = BTreeMap::new();
        let mut next = 1u32;
        for line in &body {
            let trimmed = line.trim_start();
            if let Some(number) = label_comment_number(trimmed) {
                mapping.entry(number).or_insert_with(|| {
                    let assigned = next;
                    next += 1;
                    assigned
                });
            } else if let Some((result, _)) = parse_assignment(trimmed)
                && let Some(number) = result.strip_prefix('%')
                && !number.is_empty()
                && number.bytes().all(|byte| byte.is_ascii_digit())
                && let Ok(number) = number.parse::<u32>()
            {
                mapping.entry(number).or_insert_with(|| {
                    let assigned = next;
                    next += 1;
                    assigned
                });
            }
        }
        if mapping.iter().any(|(old, new)| old != new) {
            for line in &mut body {
                if let Some(number) = label_comment_number(line.trim_start())
                    && let Some(new) = mapping.get(&number)
                {
                    *line = replace_label_comment_number(line, *new);
                }
                *line = renumber_numbers(line, &mapping);
            }
            for point in &mut emitter.points {
                point.instruction = renumber_numbers(&point.instruction, &mapping);
            }
        }
        self.body.splice(start + 1..end, body);
        Ok(())
    }

    pub(crate) fn finish(mut self) -> String {
        let insert = self
            .body
            .iter()
            .position(|line| line.starts_with("attributes #"))
            .unwrap_or(self.body.len());
        for (offset, line) in self.new_declarations.into_iter().enumerate() {
            self.body.insert(insert + offset, line);
        }
        let define = self
            .body
            .iter()
            .position(|line| line.starts_with("define "))
            .unwrap_or(self.body.len());
        for (offset, line) in self.new_globals.into_iter().enumerate() {
            self.body.insert(define + offset, line);
        }
        self.body.extend(self.new_attributes);
        let mut out = String::new();
        for line in &self.body {
            out.push_str(line);
            out.push('\n');
        }
        for (name, value) in &self.named {
            out.push_str(&format!("!{name} = {value}\n"));
        }
        for (id, value) in &self.numbered {
            out.push_str(&format!("!{id} = {value}\n"));
        }
        out
    }
}

pub(crate) struct SignatureElement {
    pub(crate) sig_id: u32,
    pub(crate) name: String,
    pub(crate) node: u32,
    pub(crate) fields: Vec<String>,
}

fn append_trace_block(body: &mut Vec<String>, code: Vec<String>, index: &mut u32) -> String {
    let id = *index;
    *index += 1;
    body.push(format!(
        "  br i1 %tr.gm, label %tr.trace.{id}, label %tr.skip.{id}"
    ));
    body.push(format!("tr.trace.{id}:"));
    body.extend(code);
    body.push(format!("  br label %tr.skip.{id}"));
    body.push(format!("tr.skip.{id}:"));
    format!("%tr.skip.{id}")
}

pub(crate) fn label_comment_number(trimmed: &str) -> Option<u32> {
    let rest = trimmed.strip_prefix("; <label>:")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}

fn replace_label_comment_number(line: &str, number: u32) -> String {
    let indent = &line[..line.len() - line.trim_start().len()];
    let Some(rest) = line.trim_start().strip_prefix("; <label>:") else {
        return line.to_owned();
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    format!("{indent}; <label>:{number}{}", &rest[digits..])
}

pub(crate) fn is_terminator(trimmed: &str) -> bool {
    trimmed.starts_with("br ")
        || trimmed.starts_with("switch ")
        || trimmed.starts_with("unreachable")
        || trimmed == "ret"
        || trimmed.starts_with("ret ")
}

fn float_literal(value: f32) -> String {
    format!("0x{:016X}", f64::from(value).to_bits())
}

fn parse_type_defs(body: &[String]) -> BTreeMap<String, TypeDef> {
    let mut defs = BTreeMap::new();
    for line in body {
        if !line.starts_with('%') {
            continue;
        }
        let Some(index) = line.find(" = type ") else {
            continue;
        };
        let name = line[..index].to_owned();
        let rhs = line[index + 8..].trim();
        let definition = if rhs.starts_with('{') && rhs.ends_with('}') {
            let inner = &rhs[1..rhs.len() - 1];
            let fields = split_top_level(inner)
                .into_iter()
                .filter_map(|field| parse_type(&field).map(|(ty, _)| ty))
                .collect();
            TypeDef::Struct(fields)
        } else if rhs.starts_with('[')
            && let Some(inner) = rhs
                .strip_prefix('[')
                .and_then(|text| text.strip_suffix(']'))
            && let Some((count, element)) = inner.split_once(" x ")
            && let Ok(count) = count.trim().parse::<u64>()
            && let Some((element, _)) = parse_type(element.trim())
        {
            TypeDef::Array(element, count)
        } else {
            TypeDef::Unknown
        };
        defs.insert(name, definition);
    }
    defs
}

fn resolve_extract(
    ty: &IrType,
    indices: &[usize],
    defs: &BTreeMap<String, TypeDef>,
) -> Option<IrType> {
    let mut current = ty.clone();
    for &index in indices {
        current = match current {
            IrType::Named(name) => match defs.get(&name)? {
                TypeDef::Struct(fields) => fields.get(index)?.clone(),
                TypeDef::Array(element, count) => {
                    if (index as u64) < *count {
                        element.clone()
                    } else {
                        return None;
                    }
                }
                TypeDef::Unknown => return None,
            },
            _ => return None,
        };
    }
    Some(current)
}

fn parse_assignment(trimmed: &str) -> Option<(&str, &str)> {
    if !trimmed.starts_with('%') {
        return None;
    }
    let (result, rest) = trimmed.split_once(" = ")?;
    Some((result, rest))
}

fn signed_opcode(opcode: &str, predicate: Option<&str>) -> Signedness {
    match opcode {
        "sdiv" | "srem" | "ashr" | "sitofp" | "sext" | "fptosi" => Signedness::Signed,
        "udiv" | "urem" | "lshr" | "uitofp" | "zext" | "fptoui" => Signedness::Unsigned,
        "icmp" => match predicate {
            Some(predicate) if predicate.starts_with('s') => Signedness::Signed,
            Some(predicate) if predicate.starts_with('u') => Signedness::Unsigned,
            _ => Signedness::Default,
        },
        _ => Signedness::Default,
    }
}

fn skip_flags(mut rest: &str) -> &str {
    loop {
        let trimmed = rest.trim_start();
        let Some((word, after)) = trimmed.split_once(' ') else {
            return trimmed;
        };
        if matches!(
            word,
            "nuw"
                | "nsw"
                | "exact"
                | "fast"
                | "nnan"
                | "ninf"
                | "nsz"
                | "arcp"
                | "contract"
                | "afn"
                | "reassoc"
                | "disjoint"
                | "volatile"
                | "atomic"
                | "inbounds"
                | "inrange"
        ) {
            rest = after;
        } else {
            return trimmed;
        }
    }
}

fn classify_instruction(
    opcode: &str,
    rest: &str,
    defs: &BTreeMap<String, TypeDef>,
) -> Option<(IrType, Signedness)> {
    let binary = [
        "add", "sub", "mul", "udiv", "sdiv", "urem", "srem", "shl", "lshr", "ashr", "and", "or",
        "xor", "fadd", "fsub", "fmul", "fdiv", "frem", "fneg",
    ];
    if binary.contains(&opcode) {
        let (ty, _) = parse_type(skip_flags(rest))?;
        return Some((ty, signed_opcode(opcode, None)));
    }
    match opcode {
        "call" => {
            let body = rest.strip_prefix("tail ").unwrap_or(rest);
            let (ty, _) = parse_type(body)?;
            Some((ty, Signedness::Default))
        }
        "phi" => {
            let (ty, _) = parse_type(rest)?;
            Some((ty, Signedness::Default))
        }
        "load" | "freeze" => {
            let (ty, _) = parse_type(skip_flags(rest))?;
            Some((ty, Signedness::Default))
        }
        "select" => {
            let (_, after_condition_type) = parse_type(rest)?;
            let after_condition = after_condition_type.trim_start().split_once(',')?.1;
            let (ty, _) = parse_type(after_condition.trim_start())?;
            Some((ty, Signedness::Default))
        }
        "icmp" | "fcmp" => {
            let (predicate, _) = rest.trim_start().split_once(' ')?;
            Some((IrType::Bool, signed_opcode(opcode, Some(predicate))))
        }
        "bitcast" | "trunc" | "zext" | "sext" | "fptrunc" | "fpext" | "fptoui" | "fptosi"
        | "uitofp" | "sitofp" | "ptrtoint" | "inttoptr" | "addrspacecast" => {
            let target = rest.split_once(" to ")?.1;
            let (ty, _) = parse_type(target.trim_start())?;
            let unsigned = matches!(opcode, "zext" | "uitofp" | "fptoui");
            let signed = matches!(opcode, "sext" | "sitofp" | "fptosi");
            let signedness = if signed {
                Signedness::Signed
            } else if unsigned {
                Signedness::Unsigned
            } else {
                Signedness::Default
            };
            Some((ty, signedness))
        }
        "extractvalue" => {
            let (aggregate, remainder) = parse_type(rest)?;
            let (_, indices) = remainder.trim_start().split_once(',')?;
            let indices: Option<Vec<usize>> = indices
                .split(',')
                .map(|index| index.trim().parse::<usize>().ok())
                .collect();
            let resolved = resolve_extract(&aggregate, &indices?, defs)?;
            Some((resolved, Signedness::Default))
        }
        "extractelement" => {
            let (vector, _) = parse_type(rest)?;
            match vector {
                IrType::Vector(element, _) => Some((*element, Signedness::Default)),
                _ => None,
            }
        }
        "insertelement" => {
            let (vector, _) = parse_type(rest)?;
            Some((vector, Signedness::Default))
        }
        _ => None,
    }
}

fn value_shape(ty: &IrType, signedness: Signedness) -> Option<(ScalarKind, u32)> {
    match ty {
        IrType::Bool => Some((ScalarKind::Bool, 1)),
        IrType::Int(32) => Some((
            if signedness == Signedness::Signed {
                ScalarKind::Int32
            } else {
                ScalarKind::Uint32
            },
            1,
        )),
        IrType::Int(64) => Some((
            if signedness == Signedness::Signed {
                ScalarKind::Int64
            } else {
                ScalarKind::Uint64
            },
            1,
        )),
        IrType::Float => Some((ScalarKind::Float32, 1)),
        IrType::Double => Some((ScalarKind::Float64, 1)),
        IrType::Vector(element, count) => {
            let (kind, components) = value_shape(element, signedness)?;
            if components != 1 || *count == 0 {
                return None;
            }
            let components = u32::try_from(*count).ok()?;
            (kind.words() * components <= MAX_PAYLOAD_WORDS).then_some((kind, components))
        }
        _ => None,
    }
}

struct Emitter<'a> {
    points: Vec<TracePoint>,
    capacity: u32,
    counter_address: u32,
    type_defs: &'a BTreeMap<String, TypeDef>,
}

impl Emitter<'_> {
    fn instruction(&mut self, line: &str) -> Option<Vec<String>> {
        let trimmed = line.trim_start();
        if trimmed.starts_with(';')
            || trimmed.starts_with("tr.")
            || trimmed.starts_with("br ")
            || trimmed.starts_with("ret")
            || trimmed.starts_with("switch ")
            || trimmed.starts_with("unreachable")
        {
            return None;
        }
        let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
        let (result, rhs) = parse_assignment(code)?;
        let (opcode, rest) = rhs.trim_start().split_once(' ')?;
        let (ty, signedness) = classify_instruction(opcode, rest, self.type_defs)?;
        let (kind, components) = value_shape(&ty, signedness)?;
        let point = u32::try_from(self.points.len()).ok()?;
        let mut lines = Vec::new();
        let mut words = Vec::new();
        self.convert_value(&mut lines, &mut words, point, result, &ty, kind, components)?;
        if u32::try_from(words.len()).ok()? > MAX_PAYLOAD_WORDS {
            return None;
        }
        lines.push(format!(
            "  %tr.slot{point} = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 {}, i32 undef, i32 undef, i32 1)",
            self.counter_address
        ));
        lines.push(format!(
            "  %tr.cmp{point} = icmp ult i32 %tr.slot{point}, {}",
            self.capacity
        ));
        lines.push(format!(
            "  %tr.cl{point} = select i1 %tr.cmp{point}, i32 %tr.slot{point}, i32 {}",
            self.capacity
        ));
        lines.push(format!("  %tr.base{point} = shl i32 %tr.cl{point}, 6"));
        lines.push(format!(
            "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %tr.base{point}, i32 undef, i32 {point}, i32 undef, i32 undef, i32 undef, i8 1)"
        ));
        for (index, word) in words.iter().enumerate() {
            let offset = PAYLOAD_WORD * 4 + 4 * index as u32;
            lines.push(format!(
                "  %tr.a{point}_{index} = add i32 %tr.base{point}, {offset}"
            ));
            lines.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %tr.a{point}_{index}, i32 undef, i32 {word}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        }
        self.points.push(TracePoint {
            result_id: point,
            instruction: code.to_owned(),
            kind,
            components,
        });
        Some(lines)
    }

    fn convert_value(
        &self,
        lines: &mut Vec<String>,
        words: &mut Vec<String>,
        point: u32,
        value: &str,
        ty: &IrType,
        kind: ScalarKind,
        components: u32,
    ) -> Option<()> {
        match ty {
            IrType::Vector(element, count) => {
                let rendered = ty.render();
                if u32::try_from(*count).ok()? != components {
                    return None;
                }
                for component in 0..components {
                    let name = format!("%tr.e{point}_{component}");
                    lines.push(format!(
                        "  {name} = extractelement {rendered} {value}, i32 {component}"
                    ));
                    self.convert_scalar(lines, words, point, component, &name, element, kind)?;
                }
                Some(())
            }
            _ => self.convert_scalar(lines, words, point, 0, value, ty, kind),
        }
    }

    fn convert_scalar(
        &self,
        lines: &mut Vec<String>,
        words: &mut Vec<String>,
        point: u32,
        component: u32,
        value: &str,
        ty: &IrType,
        kind: ScalarKind,
    ) -> Option<()> {
        match (ty, kind) {
            (IrType::Int(32), _) => words.push(value.to_owned()),
            (IrType::Bool, _) => {
                let name = format!("%tr.z{point}_{component}");
                lines.push(format!("  {name} = zext i1 {value} to i32"));
                words.push(name);
            }
            (IrType::Float, _) => {
                let name = format!("%tr.f{point}_{component}");
                lines.push(format!("  {name} = bitcast float {value} to i32"));
                words.push(name);
            }
            (IrType::Int(64), _) => {
                let low = format!("%tr.lo{point}_{component}");
                let shifted = format!("%tr.sh{point}_{component}");
                let high = format!("%tr.hi{point}_{component}");
                lines.push(format!("  {low} = trunc i64 {value} to i32"));
                lines.push(format!("  {shifted} = lshr i64 {value}, 32"));
                lines.push(format!("  {high} = trunc i64 {shifted} to i32"));
                words.push(low);
                words.push(high);
            }
            (IrType::Double, _) => {
                let bits = format!("%tr.d{point}_{component}");
                lines.push(format!("  {bits} = bitcast double {value} to i64"));
                let low = format!("%tr.lo{point}_{component}");
                let shifted = format!("%tr.sh{point}_{component}");
                let high = format!("%tr.hi{point}_{component}");
                lines.push(format!("  {low} = trunc i64 {bits} to i32"));
                lines.push(format!("  {shifted} = lshr i64 {bits}, 32"));
                lines.push(format!("  {high} = trunc i64 {shifted} to i32"));
                words.push(low);
                words.push(high);
            }
            _ => return None,
        }
        Some(())
    }
}

fn renumber_numbers(text: &str, mapping: &BTreeMap<u32, u32>) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let start = index + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > start
                && let Ok(number) = text[start..end].parse::<u32>()
                && let Some(assigned) = mapping.get(&number)
            {
                out.push('%');
                out.push_str(&assigned.to_string());
                index = end;
                continue;
            }
        }
        let ch = text[index..]
            .chars()
            .next()
            .expect("valid character boundary");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

pub(crate) fn metadata_string(token: &str) -> Option<&str> {
    let inner = token.strip_prefix("!\"")?.strip_suffix('"')?;
    Some(inner)
}

pub(crate) fn parse_tagged_u32(token: &str) -> Option<u32> {
    token.split_whitespace().nth(1)?.parse().ok()
}

pub(crate) fn entry_export_name(raw: &str) -> String {
    let text = raw
        .strip_prefix('\u{1}')
        .or_else(|| raw.strip_prefix("\\01"))
        .unwrap_or(raw);
    if let Some(rest) = text.strip_prefix('?') {
        let end = rest.find("@@").unwrap_or(rest.len());
        let segment = rest[..end].split('@').next().unwrap_or(&rest[..end]);
        return segment.to_owned();
    }
    text.to_owned()
}

fn shader_kind_stage(kind: u32) -> Option<TraceStage> {
    Some(match kind {
        0 => TraceStage::Fragment,
        1 => TraceStage::Vertex,
        2 => TraceStage::Geometry,
        3 => TraceStage::TessellationControl,
        4 => TraceStage::TessellationEvaluation,
        5 => TraceStage::Compute,
        7 => TraceStage::RayGeneration,
        8 => TraceStage::Intersection,
        9 => TraceStage::AnyHit,
        10 => TraceStage::ClosestHit,
        11 => TraceStage::Miss,
        12 => TraceStage::Callable,
        13 => TraceStage::Mesh,
        14 => TraceStage::Task,
        15 => TraceStage::Compute,
        _ => return None,
    })
}

pub(crate) fn reference_id(token: &str) -> Option<u32> {
    let rest = token.trim().strip_prefix('!')?;
    if rest.is_empty() || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

pub(crate) fn tuple(operands: &[String]) -> String {
    format!("!{{{}}}", operands.join(", "))
}

pub(crate) fn tuple_operands(value: &str) -> Result<Vec<String>> {
    let trimmed = value.trim();
    let rest = trimmed
        .strip_prefix("!{")
        .and_then(|text| text.strip_suffix('}'))
        .ok_or(Error::DxilMalformed("expected metadata tuple"))?;
    Ok(split_top_level(rest))
}

pub(crate) fn split_top_level(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in text.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
            continue;
        }
        match ch {
            '"' => quoted = true,
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                let token = text[start..index].trim();
                if !token.is_empty() {
                    tokens.push(token.to_owned());
                }
                start = index + 1;
            }
            _ => {}
        }
    }
    let token = text[start..].trim();
    if !token.is_empty() {
        tokens.push(token.to_owned());
    }
    tokens
}

pub(crate) fn function_symbol(text: &str) -> Option<String> {
    let index = text.find('@')?;
    let rest = &text[index + 1..];
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')? + 2;
        return Some(rest[..end].to_owned());
    }
    let end = rest
        .find(|ch: char| ch.is_whitespace() || ch == '(')
        .unwrap_or(rest.len());
    Some(rest[..end].to_owned())
}

pub(crate) fn declaration_symbol(line: &str) -> Option<String> {
    let index = line.find('@')?;
    let rest = &line[index + 1..];
    let end = rest.find('(')?;
    Some(rest[..end].to_owned())
}

pub(crate) fn function_definition_symbol(line: &str) -> Option<String> {
    if !line.starts_with("define ") {
        return None;
    }
    function_symbol(line)
}

fn matching_delimiter(bytes: &[u8], open_index: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escaped = false;
    for (index, byte) in bytes.iter().enumerate().skip(open_index) {
        if quoted {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                quoted = false;
            }
            continue;
        }
        if *byte == b'"' {
            quoted = true;
        } else if *byte == open {
            depth += 1;
        } else if *byte == close {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

pub(crate) fn parse_type(input: &str) -> Option<(IrType, &str)> {
    let s = input.trim_start();
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[0] == b'<' {
        let close = matching_delimiter(bytes, 0, b'<', b'>')?;
        let inner = s[1..close].trim();
        let (count, element) = inner.split_once(" x ")?;
        let count: u64 = count.trim().parse().ok()?;
        let (element, remainder) = parse_type(element.trim())?;
        if !remainder.trim().is_empty() {
            return None;
        }
        let mut after = &s[close + 1..];
        if let Some(rest) = after.strip_prefix('*') {
            return Some((IrType::Pointer, rest));
        }
        after = after.trim_start();
        return Some((IrType::Vector(Box::new(element), count), after));
    }
    if bytes[0] == b'%' {
        let end = if let Some(stripped) = s.strip_prefix("%\"") {
            let mut escaped = false;
            let mut end = s.len();
            for (index, ch) in stripped.char_indices() {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    end = index + 3;
                    break;
                }
            }
            end
        } else {
            s[1..]
                .find(|ch: char| {
                    ch.is_whitespace()
                        || matches!(ch, ',' | '*' | '(' | ')' | '[' | ']' | '{' | '}')
                })
                .map_or(s.len(), |offset| offset + 1)
        };
        let after = &s[end..];
        if let Some(rest) = after.strip_prefix('*') {
            return Some((IrType::Pointer, rest));
        }
        return Some((IrType::Named(s[..end].to_owned()), after));
    }
    if bytes[0] == b'[' {
        let close = matching_delimiter(bytes, 0, b'[', b']')?;
        let after = &s[close + 1..];
        if let Some(rest) = after.strip_prefix('*') {
            return Some((IrType::Pointer, rest));
        }
        return Some((IrType::Other, after));
    }
    if bytes[0] == b'{' {
        let close = matching_delimiter(bytes, 0, b'{', b'}')?;
        let after = &s[close + 1..];
        if let Some(rest) = after.strip_prefix('*') {
            return Some((IrType::Pointer, rest));
        }
        return Some((IrType::Other, after));
    }
    if bytes[0] == b'(' {
        let close = matching_delimiter(bytes, 0, b'(', b')')?;
        let after = &s[close + 1..];
        if let Some(rest) = after.strip_prefix('*') {
            return Some((IrType::Pointer, rest));
        }
        return Some((IrType::Other, after));
    }
    let end = s
        .find(|ch: char| {
            ch.is_whitespace() || matches!(ch, ',' | '*' | '(' | ')' | '[' | ']' | '{' | '}')
        })
        .unwrap_or(s.len());
    let word = &s[..end];
    let ty = match word {
        "void" => IrType::Void,
        "float" => IrType::Float,
        "double" => IrType::Double,
        "half" => IrType::Half,
        "ptr" => IrType::Pointer,
        "label" | "metadata" | "token" | "x86_mmx" => IrType::Other,
        word if word.starts_with('i') && word[1..].parse::<u32>().is_ok_and(|width| width > 0) => {
            let width: u32 = word[1..].parse().ok()?;
            if width == 1 {
                IrType::Bool
            } else {
                IrType::Int(width)
            }
        }
        _ => IrType::Other,
    };
    let after = &s[end..];
    if let Some(rest) = after.strip_prefix('*') {
        return Some((IrType::Pointer, rest));
    }
    Some((ty, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPUTE_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%dx.types.Handle = type { i8* }
%struct.RWByteAddressBuffer = type { i32 }

define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 1, i32 0, i32 0, i1 false)
  %2 = call i32 @dx.op.threadId.i32(i32 93, i32 0)
  %3 = mul i32 %2, 3
  %4 = add i32 %3, 7
  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %1, i32 0, i32 undef, i32 %4, i32 undef, i32 undef, i32 undef, i8 1)
  ret void
}

declare i32 @dx.op.threadId.i32(i32, i32) #0
declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1) #1
declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8) #2

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind readonly }
attributes #2 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.shaderModel = !{!2}
!dx.resources = !{!3}
!dx.entryPoints = !{!7}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{!"cs", i32 6, i32 0}
!3 = !{null, !4, null, null}
!4 = !{!5}
!5 = !{i32 0, %struct.RWByteAddressBuffer* undef, !"", i32 0, i32 0, i32 1, i32 11, i1 false, i1 false, i1 false, null}
!6 = !{i32 0, i64 16, i32 4}
!7 = !{void ()* @main, !"main", null, !3, !6}
"#;

    #[test]
    fn instruments_dxil_compute_values_and_reserves_uav() {
        let result = instrument(
            COMPUTE_IR,
            Invocation::Compute { x: 1, y: 2, z: 0 },
            8,
            1 << 7,
        )
        .expect("instrumented");
        assert_eq!(result.uav_slot, 6);
        assert_eq!(result.capacity, 8);
        assert_eq!(result.buffer_bytes, 10 * 64);
        assert_eq!(result.counter_offset, 9 * 64);
        assert!(
            result
                .ir
                .contains("%tr.h = call %dx.types.Handle @dx.op.createHandle")
        );
        assert!(result.ir.contains("tr.reject:"));
        assert!(
            result
                .ir
                .contains("br i1 %tr.gm, label %tr.body, label %tr.reject")
        );
        assert!(result.ir.contains("!\"\""));
        assert!(result.ir.contains("i32 6"));
        assert_eq!(result.points.len(), 3);
        assert_eq!(result.points[0].kind, ScalarKind::Uint32);
        assert_eq!(result.points[1].kind, ScalarKind::Uint32);
        assert_eq!(result.points[1].instruction, "%3 = mul i32 %2, 3");
        assert_eq!(result.points[2].instruction, "%4 = add i32 %3, 7");
        assert!(result.ir.contains("atomicBinOp.i32(i32 78"));
    }

    #[test]
    fn instruments_branchy_task_shader_without_skipping_dispatch_flow() {
        let body = r#"define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 1, i32 0, i32 0, i1 false)
  %2 = call i32 @dx.op.threadId.i32(i32 93, i32 0)
  %3 = icmp eq i32 %2, 0
  br i1 %3, label %4, label %6

; <label>:4                                       ; preds = %0
  %5 = add i32 %2, 1
  br label %8

; <label>:6                                       ; preds = %0
  %7 = add i32 %2, 2
  br label %8

; <label>:8                                       ; preds = %6, %4
  %9 = phi i32 [ %5, %4 ], [ %7, %6 ]
  %10 = add i32 %9, 3
  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %1, i32 0, i32 undef, i32 %10, i32 undef, i32 undef, i32 undef, i8 1)
  ret void
}"#;
        let original = COMPUTE_IR
            .split_once("define void @main() {")
            .expect("function")
            .1
            .split_once("}\n")
            .expect("function end")
            .0;
        let original = format!("define void @main() {{{original}}}");
        let ir = COMPUTE_IR
            .replace(&original, body)
            .replace("!\"cs\", i32 6, i32 0", "!\"as\", i32 6, i32 6");
        let result = instrument(&ir, Invocation::Task { x: 1, y: 0, z: 0 }, 8, 0)
            .expect("instrumented task shader");
        assert!(!result.ir.contains("tr.reject:"));
        assert!(result.ir.contains("; <label>:4"));
        assert!(result.ir.contains("%9 = phi i32 [ %5, %tr.skip.1 ]"));
        assert!(result.ir.contains("[ %7, %tr.skip.2 ]"));
        assert!(result.ir.contains("tr.trace.0:"));
        assert!(result.ir.contains("tr.trace.3:"));
        assert!(
            result
                .points
                .iter()
                .any(|point| { point.instruction == "%10 = add i32 %9, 3" })
        );
    }

    #[test]
    fn instruments_mesh_and_task_dispatch_invocations() {
        for (profile, invocation) in [
            (
                "!\"ms\", i32 6, i32 6",
                Invocation::Mesh { x: 2, y: 3, z: 0 },
            ),
            (
                "!\"as\", i32 6, i32 6",
                Invocation::Task { x: 4, y: 5, z: 1 },
            ),
        ] {
            let ir = COMPUTE_IR.replace("!\"cs\", i32 6, i32 0", profile);
            let result = instrument(&ir, invocation, 8, 0).expect("instrumented dispatch shader");
            assert!(result.points.len() >= 2);
            assert!(result.ir.contains("dx.op.threadId.i32(i32 93, i32 0)"));
            assert!(result.ir.contains("dx.op.threadId.i32(i32 93, i32 1)"));
            assert!(result.ir.contains("dx.op.threadId.i32(i32 93, i32 2)"));
            assert!(result.ir.contains("%tr.gm = and i1"));
        }
    }

    #[test]
    fn rejects_invalid_capacity_and_unused_metadata() {
        assert!(matches!(
            instrument(COMPUTE_IR, Invocation::Compute { x: 0, y: 0, z: 0 }, 0, 0),
            Err(Error::TraceCapacity { .. })
        ));
        assert!(matches!(
            instrument(
                "target datalayout = \"\"\n",
                Invocation::Compute { x: 0, y: 0, z: 0 },
                8,
                0
            ),
            Err(Error::DxilMalformed(_))
        ));
    }

    const FRAGMENT_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%dx.types.Handle = type { i8* }
%struct.RWByteAddressBuffer = type { i32 }

define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandle(i32 57, i8 1, i32 0, i32 0, i1 false)
  %2 = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 0, i32 undef)
  call void @dx.op.storeOutput.f32(i32 5, i32 0, i32 0, i8 0, float %2)
  ret void
}

declare float @dx.op.loadInput.f32(i32, i32, i32, i8, i32) #0
declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1) #1
declare void @dx.op.storeOutput.f32(i32, i32, i32, i8, float) #2

attributes #0 = { nounwind readnone }
attributes #1 = { nounwind readonly }
attributes #2 = { nounwind }

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.shaderModel = !{!3}
!dx.resources = !{!4}
!dx.entryPoints = !{!8}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 3}
!3 = !{!"ps", i32 6, i32 7}
!4 = !{null, !5, null, null}
!5 = !{!6}
!6 = !{i32 0, %struct.RWByteAddressBuffer* undef, !"", i32 0, i32 0, i32 1, i32 11, i1 false, i1 false, i1 false, null}
!8 = !{void ()* @main, !"main", !9, !4, !17}
!9 = !{!10, !14, null}
!10 = !{!11}
!11 = !{i32 0, !"TEXCOORD", i8 9, i8 0, !12, i8 2, i32 1, i8 2, i8 0, i8 0, !13}
!12 = !{i32 0}
!13 = !{i32 3, i32 3}
!14 = !{!15}
!15 = !{i32 0, !"SV_Target", i8 9, i8 16, !12, i8 0, i32 1, i8 4, i8 0, i8 0, !16}
!16 = !{i32 3, i32 15}
!17 = !{i32 0, i64 16}
"#;

    const VERTEX_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

define void @main() {
  ret void
}

!llvm.ident = !{!0}
!dx.version = !{!1}
!dx.shaderModel = !{!2}
!dx.entryPoints = !{!3}

!0 = !{!"dxc(private) 1.8.0.5049 (d72f75ee3)"}
!1 = !{i32 1, i32 0}
!2 = !{!"vs", i32 6, i32 0}
!3 = !{void ()* @main, !"main", null, null, null}
"#;

    #[test]
    fn instruments_fragment_with_missing_position_and_sm67_flags() {
        let result = instrument(FRAGMENT_IR, Invocation::Fragment { x: 1, y: 2 }, 8, 1 << 7)
            .expect("instrumented");
        assert_eq!(result.uav_slot, 6);
        assert!(result.ir.contains("%tr.gm = and i1"));
        assert!(result.ir.contains("SV_Position"));
        assert!(result.ir.contains("i32 1, !\"SV_Position\""));
        assert!(result.ir.contains("i8 1, i8 0"));
        assert!(result.ir.contains("i64 8589934608"));
        assert!(
            result
                .ir
                .contains("br i1 %tr.gm, label %tr.body, label %tr.reject")
        );
    }

    #[test]
    fn instruments_vertex_guard_and_allocates_input_rows() {
        let result = instrument(
            VERTEX_IR,
            Invocation::Vertex {
                vertex: 3,
                instance: 1,
            },
            8,
            0,
        )
        .expect("instrumented");
        assert_eq!(result.points.len(), 0);
        assert_eq!(result.uav_slot, 7);
        assert!(result.ir.contains("SV_VertexID"));
        assert!(result.ir.contains("SV_InstanceID"));
        assert!(result.ir.contains("i64 65552"));
        assert!(result.ir.contains("!dx.resources"));
        assert!(
            result
                .ir
                .contains("%tr.gvid = call i32 @dx.op.loadInput.i32")
        );
        assert!(result.ir.contains("%tr.gc0 = icmp eq i32 %tr.gvid, 3"));
        assert!(result.ir.contains("%tr.gc1 = icmp eq i32 %tr.giid, 1"));
    }

    #[test]
    fn splits_metadata_and_parses_types() {
        let tokens = split_top_level("i32 0, !{!5, !8}, !\"class<foo, bar>\"");
        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[1], "!{!5, !8}");
        assert_eq!(parse_type("<4 x float>").unwrap().0.render(), "<4 x float>");
        assert_eq!(parse_type("i32*").unwrap().0, IrType::Pointer);
        assert_eq!(parse_type("i64").unwrap().0, IrType::Int(64));
        assert_eq!(float_literal(0.5), "0x3FE0000000000000");
    }

    const LIBRARY_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

%dx.types.Handle = type { i8* }
%struct.Payload = type { i32 }
%struct.RWByteAddressBuffer = type { i32 }
%"class.RWStructuredBuffer<unsigned int>" = type { i32 }

@"\01?Out@@3V?$RWStructuredBuffer@I@@A" = external constant %dx.types.Handle, align 4

define void @"\01?RayGen@@YAXXZ"() {
  %1 = load %dx.types.Handle, %dx.types.Handle* @"\01?Out@@3V?$RWStructuredBuffer@I@@A", align 4
  %2 = alloca %struct.Payload, align 8
  %3 = getelementptr inbounds %struct.Payload, %struct.Payload* %2, i32 0, i32 0
  store i32 0, i32* %3, align 8
  %4 = call i32 @dx.op.dispatchRaysIndex.i32(i32 145, i8 0)
  %5 = mul i32 %4, 3
  %6 = add i32 %5, 7
  store i32 %6, i32* %3, align 4
  ret void
}

define void @"\01?Miss@@YAXUPayload@@@Z"(%struct.Payload* %payload) {
  ret void
}

declare i32 @dx.op.dispatchRaysIndex.i32(i32, i8) #0

attributes #0 = { nounwind readnone }

!dx.version = !{!0}
!dx.shaderModel = !{!1}
!dx.resources = !{!2}
!dx.entryPoints = !{!5, !7, !9}
!0 = !{i32 1, i32 6}
!1 = !{!"lib", i32 6, i32 6}
!2 = !{!3}
!3 = !{null, !4, null, null}
!4 = !{!10}
!10 = !{i32 0, %"class.RWStructuredBuffer<unsigned int>"* bitcast (%dx.types.Handle* @"\01?Out@@3V?$RWStructuredBuffer@I@@A" to %"class.RWStructuredBuffer<unsigned int>"*), !"Out", i32 0, i32 0, i32 1, i32 12, i1 false, i1 false, i1 false, !11}
!11 = !{i32 1, i32 4}
!5 = !{null, !"", null, !2, null}
!6 = !{i32 0}
!7 = !{void (%struct.Payload*)* @"\01?Miss@@YAXUPayload@@@Z", !"\01?Miss@@YAXUPayload@@@Z", null, null, !8}
!8 = !{i32 8, i32 11, i32 6, i32 4, i32 5, !6}
!9 = !{void ()* @"\01?RayGen@@YAXXZ", !"\01?RayGen@@YAXXZ", null, null, !12}
!12 = !{i32 8, i32 7, i32 5, !6}
"#;

    #[test]
    fn lists_library_exports_with_demangled_names_and_stages() {
        let exports = library_exports(LIBRARY_IR).expect("exports");
        assert_eq!(
            exports,
            vec![
                LibraryExport {
                    name: "Miss".to_owned(),
                    stage: TraceStage::Miss,
                },
                LibraryExport {
                    name: "RayGen".to_owned(),
                    stage: TraceStage::RayGeneration,
                },
            ]
        );
    }

    #[test]
    fn instruments_sm66_library_export_with_global_handle_and_hoists_allocas() {
        let invocation = Invocation::Ray {
            stage: TraceStage::RayGeneration,
            x: 1,
            y: 0,
            z: 0,
        };
        let result = instrument_library(LIBRARY_IR, "RayGen", invocation, 8, 0)
            .expect("instrumented library");
        assert_eq!(result.uav_slot, 7);
        assert_eq!(result.points.len(), 3);
        assert!(
            result
                .ir
                .contains("@lampas.trace = external constant %dx.types.Handle, align 4")
        );
        assert!(result.ir.contains(
            "%tr.lib = call %dx.types.Handle @dx.op.createHandleForLib.dx.types.Handle(i32 160, %dx.types.Handle %tr.raw)"
        ));
        assert!(result.ir.contains(
            "%tr.h = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %tr.lib, %dx.types.ResourceProperties { i32 4107, i32 0 })"
        ));
        assert!(result.ir.contains("%tr.gc0 = icmp eq i32 %tr.gr0, 1"));
        assert!(result.ir.contains("%tr.gc1 = icmp eq i32 %tr.gr1, 0"));
        assert!(
            result
                .ir
                .contains("%struct.RWByteAddressBuffer* bitcast (%dx.types.Handle* @lampas.trace to %struct.RWByteAddressBuffer*)")
        );
        let alloc_index = result.ir.find("%1 = alloca %struct.Payload").unwrap();
        let guard_index = result.ir.find("%tr.gr0 =").unwrap();
        assert!(alloc_index < guard_index);
        assert!(result.ir.contains("%2 = load %dx.types.Handle"));
        assert_eq!(
            result.points[0].instruction,
            "%4 = call i32 @dx.op.dispatchRaysIndex.i32(i32 145, i8 0)"
        );
        assert_eq!(result.points[1].instruction, "%5 = mul i32 %4, 3");
        assert!(result.ir.contains("dx.op.bufferStore.i32"));
        assert!(result.ir.contains("dx.op.atomicBinOp.i32"));
        let global_index = result.ir.find("@lampas.trace =").unwrap();
        let define_index = result.ir.find("define void").unwrap();
        assert!(global_index < define_index);
    }

    #[test]
    fn instruments_sm63_library_with_typed_handle_and_skips_unused_trace_declarations() {
        let old_library =
            LIBRARY_IR.replace("!{!\"lib\", i32 6, i32 6}", "!{!\"lib\", i32 6, i32 3}");
        let invocation = Invocation::Ray {
            stage: TraceStage::RayGeneration,
            x: 0,
            y: 0,
            z: 0,
        };
        let result = instrument_library(&old_library, "RayGen", invocation, 8, 0)
            .expect("instrumented old library");
        assert!(
            result
                .ir
                .contains("@lampas.trace = external constant %struct.RWByteAddressBuffer, align 4")
        );
        assert!(result.ir.contains(
            "%tr.raw = load %struct.RWByteAddressBuffer, %struct.RWByteAddressBuffer* @lampas.trace, align 4"
        ));
        assert!(result.ir.contains(
            "%tr.h = call %dx.types.Handle @dx.op.createHandleForLib.struct.RWByteAddressBuffer(i32 160, %struct.RWByteAddressBuffer %tr.raw)"
        ));
        assert!(
            result
                .ir
                .contains("%struct.RWByteAddressBuffer* @lampas.trace, !\"\"")
        );
        let miss = instrument_library(
            &old_library,
            "Miss",
            Invocation::Ray {
                stage: TraceStage::Miss,
                x: 0,
                y: 0,
                z: 0,
            },
            8,
            0,
        )
        .expect("instrumented empty library export");
        assert!(miss.points.is_empty());
        assert!(!miss.ir.contains("dx.op.bufferStore"));
        assert!(!miss.ir.contains("dx.op.atomicBinOp"));
    }

    const NODE_IR: &str = r#"target datalayout = "e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64"
target triple = "dxil-ms-dx"

define void @node_main() {
  %1 = call i32 @dx.op.threadId.i32(i32 93, i32 0)
  %2 = add i32 %1, 3
  ret void
}

declare i32 @dx.op.threadId.i32(i32, i32) #0

attributes #0 = { nounwind readnone }

!dx.version = !{!0}
!dx.shaderModel = !{!1}
!dx.entryPoints = !{!2, !3}
!0 = !{i32 1, i32 8}
!1 = !{!"lib", i32 6, i32 8}
!2 = !{null, !"", null, null, null}
!3 = !{void ()* @node_main, !"node_main", null, null, !4}
!4 = !{i32 8, i32 15, i32 4, !5}
!5 = !{i32 1, i32 1, i32 1}
"#;

    #[test]
    fn instruments_work_graph_node_export_as_compute_without_resources() {
        let exports = library_exports(NODE_IR).expect("node exports");
        assert_eq!(
            exports,
            vec![LibraryExport {
                name: "node_main".to_owned(),
                stage: TraceStage::Compute,
            }]
        );
        let result = instrument_library(
            NODE_IR,
            "node_main",
            Invocation::Compute { x: 1, y: 0, z: 0 },
            8,
            0,
        )
        .expect("instrumented node shader");
        assert!(result.ir.contains("!dx.resources = !{!"));
        assert!(
            result
                .ir
                .contains("@lampas.trace = external constant %dx.types.Handle")
        );
        assert!(result.ir.contains("%tr.gc0 = icmp eq i32 %tr.gtx, 1"));
        assert_eq!(result.ir.matches("i64 8589934608").count(), 2);
        assert_eq!(result.points.len(), 2);
        assert_eq!(result.points[1].instruction, "%2 = add i32 %1, 3");
    }

    #[test]
    fn rejects_missing_or_mismatched_library_exports() {
        let invocation = Invocation::Ray {
            stage: TraceStage::Callable,
            x: 0,
            y: 0,
            z: 0,
        };
        let error = instrument_library(LIBRARY_IR, "RayGen", invocation, 8, 0).unwrap_err();
        assert!(matches!(error, Error::DxilUnsupported(_)));
        let error = instrument_library(LIBRARY_IR, "Missing", invocation, 8, 0).unwrap_err();
        assert!(matches!(error, Error::DxilUnsupported(_)));
        assert_eq!(entry_export_name("\\01?RayGen@@YAXXZ"), "RayGen");
        assert_eq!(entry_export_name("\u{1}?Miss@@YAXUPayload@@@Z"), "Miss");
        assert_eq!(entry_export_name("main"), "main");
    }
}
