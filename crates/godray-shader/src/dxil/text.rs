use std::collections::{BTreeMap, HashMap};

use crate::error::{Error, Result};
use crate::trace::TraceStage;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UavRanges {
    ranges: Vec<(u64, u64)>,
}

impl UavRanges {
    pub fn reserve(&mut self, lower: u32, count: u32) {
        let start = u64::from(lower);
        let end = if count == u32::MAX {
            1u64 << 32
        } else {
            start.saturating_add(u64::from(count)).min(1u64 << 32)
        };
        if end > start {
            self.ranges.push((start, end));
        }
    }

    pub fn bitmask(&self) -> u32 {
        (0..8).fold(0u32, |mask, slot| {
            if self.contains(slot) {
                mask | (1 << slot)
            } else {
                mask
            }
        })
    }

    pub fn mask64(&self) -> u64 {
        (0..64).fold(0u64, |mask, slot| {
            if self.contains(slot) {
                mask | (1u64 << slot)
            } else {
                mask
            }
        })
    }

    pub fn merge(&mut self, other: &Self) {
        self.ranges.extend_from_slice(&other.ranges);
    }

    fn contains(&self, slot: u32) -> bool {
        let slot = u64::from(slot);
        self.ranges
            .iter()
            .any(|&(start, end)| slot >= start && slot < end)
    }

    fn next_free(&self) -> Option<u32> {
        let limit = 1u64 << 32;
        let mut slot = 0u64;
        while slot < limit {
            let mut advanced = false;
            for &(start, end) in &self.ranges {
                if slot >= start && slot < end {
                    slot = end;
                    advanced = true;
                }
            }
            if !advanced {
                return u32::try_from(slot).ok();
            }
        }
        None
    }
}

pub(crate) struct DxilDebug {
    locations: HashMap<u32, crate::debug::SourceLocation>,
}

impl DxilDebug {
    pub(crate) fn location(&self, line: &str) -> Option<crate::debug::SourceLocation> {
        let id = crate::debug::debug_attachment_id(line)?;
        self.locations.get(&id).cloned()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum IrType {
    Void,
    Bool,
    Int(u32),
    Float,
    Double,
    Half,
    BFloat,
    Pointer,
    Named(String),
    Vector(Box<IrType>, u64),
    Other,
}

impl IrType {
    pub fn render(&self) -> String {
        match self {
            Self::Void => "void".to_owned(),
            Self::Bool => "i1".to_owned(),
            Self::Int(width) => format!("i{width}"),
            Self::Float => "float".to_owned(),
            Self::Double => "double".to_owned(),
            Self::Half => "half".to_owned(),
            Self::BFloat => "bfloat".to_owned(),
            Self::Pointer => "i8*".to_owned(),
            Self::Named(name) => name.clone(),
            Self::Vector(element, count) => format!("<{count} x {}>", element.render()),
            Self::Other => "i8".to_owned(),
        }
    }
}

pub struct TraceResource {
    pub slot: u32,
    pub range_id: u32,
    pub library_symbol: Option<String>,
}

pub struct EntryPoint {
    pub node: u32,
    pub symbol: String,
    pub export_name: String,
}

pub struct ModuleText {
    pub(crate) body: Vec<String>,
    named: Vec<(String, String)>,
    numbered: BTreeMap<u32, String>,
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

    pub(crate) fn debug_resolver(&self) -> DxilDebug {
        let entries: HashMap<u32, String> = self
            .numbered
            .iter()
            .map(|(id, value)| (*id, value.clone()))
            .collect();
        let mut locations = HashMap::new();
        for (&id, value) in &self.numbered {
            if !value.starts_with("!DILocation(") {
                continue;
            }
            let Some((line, column, scope)) = crate::debug::metadata_location_fields(value) else {
                continue;
            };
            let file = scope.and_then(|scope| crate::debug::resolve_metadata_file(&entries, scope));
            locations.insert(id, crate::debug::SourceLocation::new(file, line, column));
        }
        DxilDebug { locations }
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

    pub(crate) fn add_global(&mut self, definition: &str) {
        if self
            .body
            .iter()
            .any(|line| line.starts_with(definition.split(" = ").next().unwrap_or(definition)))
            || self
                .new_globals
                .iter()
                .any(|line| line.starts_with(definition.split(" = ").next().unwrap_or(definition)))
        {
            return;
        }
        self.new_globals.push(definition.to_owned());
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
    ) -> Result<(Option<u32>, Vec<SignatureElement>)> {
        self.signature_side_elements_at(entry_node, 0)
    }

    pub(crate) fn signature_side_elements(
        &self,
        entry_node: u32,
        side: usize,
    ) -> Result<(Option<u32>, Vec<SignatureElement>)> {
        self.signature_side_elements_at(entry_node, side)
    }

    fn signature_side_elements_at(
        &self,
        entry_node: u32,
        side: usize,
    ) -> Result<(Option<u32>, Vec<SignatureElement>)> {
        let fields = self.entry_fields(entry_node)?;
        let signature = fields.get(2).and_then(|token| reference_id(token));
        let Some(signature_id) = signature else {
            return Ok((None, Vec::new()));
        };
        let signature_fields = tuple_operands(self.node(signature_id)?)?;
        let input_list = signature_fields
            .get(side)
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
        self.ensure_signature_element_at(entry_node, semantic, template, required_mask, None)
    }

    pub(crate) fn ensure_signature_element_at(
        &mut self,
        entry_node: u32,
        semantic: &str,
        template: &[&str],
        required_mask: u32,
        preferred_row: Option<u32>,
    ) -> Result<u32> {
        let (signature_id, elements) = self.signature_elements(entry_node)?;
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
        let used_rows = preferred_row.unwrap_or(used_rows);
        let sig_id = elements.len() as u32;
        let shared = self.add_node("!{i32 0}".to_owned());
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
        reserved_uav_slots: &UavRanges,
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
        let mut reserved = reserved_uav_slots.clone();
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
                .and_then(|token| parse_register_count(token))
                .unwrap_or(1)
                .max(1);
            if space == 0 {
                reserved.reserve(lower, count);
            }
        }
        let slot = reserved.next_free().ok_or_else(|| {
            Error::DxilUnsupported(
                "shader and root signature occupy every UAV register slot".to_owned(),
            )
        })?;
        let range_id = records.len() as u32;
        let library_symbol = library.then(|| {
            let symbol = "@godray.trace".to_owned();
            if binding {
                self.new_globals
                    .push("@godray.trace = external constant %dx.types.Handle, align 4".to_owned());
            } else {
                self.new_globals.push(
                    "@godray.trace = external constant %struct.RWByteAddressBuffer, align 4"
                        .to_owned(),
                );
            }
            symbol
        });
        let type_pointer = match (&library_symbol, binding) {
            (Some(_), true) => {
                "%struct.RWByteAddressBuffer* bitcast (%dx.types.Handle* @godray.trace to %struct.RWByteAddressBuffer*)"
                    .to_owned()
            }
            (Some(_), false) => "%struct.RWByteAddressBuffer* @godray.trace".to_owned(),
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

    pub(crate) fn validator_version(&self) -> (u32, u32) {
        let Some(value) = self.named_value("dx.valver") else {
            return (1, 0);
        };
        let Ok(operands) = tuple_operands(value) else {
            return (1, 0);
        };
        let Some(id) = operands.first().and_then(|token| reference_id(token)) else {
            return (1, 0);
        };
        let Ok(node) = self.node(id) else {
            return (1, 0);
        };
        let Ok(fields) = tuple_operands(node) else {
            return (1, 0);
        };
        (
            fields
                .first()
                .and_then(|token| parse_tagged_u32(token))
                .unwrap_or(1),
            fields
                .get(1)
                .and_then(|token| parse_tagged_u32(token))
                .unwrap_or(0),
        )
    }

    pub(crate) fn uavs_at_every_stage_required(&self) -> bool {
        if !self.is_library() {
            return false;
        }
        let (major, minor) = self.validator_version();
        major == 1 && minor < 8
    }

    pub(crate) fn ensure_stage_flags(&mut self, entry_node: u32, stage: TraceStage) -> Result<()> {
        let mut required = 1u64 << 4;
        if (!self.is_library()
            && matches!(
                stage,
                TraceStage::Vertex
                    | TraceStage::Geometry
                    | TraceStage::TessellationControl
                    | TraceStage::TessellationEvaluation
            ))
            || self.uavs_at_every_stage_required()
        {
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

    pub(crate) fn clear_entry_flags(&mut self, required: u64) -> Result<()> {
        for node in self.entry_node_ids()? {
            let fields = self.entry_fields(node)?;
            let properties = fields.get(4).cloned().unwrap_or_else(|| "null".to_owned());
            if properties == "null" {
                continue;
            }
            let Some(properties_id) = reference_id(&properties) else {
                return Err(Error::DxilMalformed("entry point properties node"));
            };
            let mut operands = tuple_operands(self.node(properties_id)?)?;
            let mut index = 0;
            while index + 1 < operands.len() {
                let tag = parse_tagged_u32(&operands[index]).unwrap_or(u32::MAX);
                if tag == 0 {
                    let value = operands[index + 1]
                        .strip_prefix("i64 ")
                        .and_then(|text| text.parse::<u64>().ok())
                        .ok_or(Error::DxilMalformed("shader flags value"))?;
                    operands[index + 1] = format!("i64 {}", value & !required);
                }
                index += 2;
            }
            self.set_node(properties_id, tuple(&operands))?;
        }
        Ok(())
    }

    pub(crate) fn function_region(&self, symbol: &str) -> Result<(usize, usize)> {
        let start_line = self
            .body
            .iter()
            .position(|line| {
                line.starts_with("define ")
                    && function_definition_symbol(line).is_some_and(|name| name == symbol)
            })
            .ok_or_else(|| {
                Error::DxilUnsupported(format!("entry function @{symbol} has no definition"))
            })?;
        let end_line = self.body[start_line + 1..]
            .iter()
            .position(|line| line.trim() == "}")
            .map(|offset| start_line + 1 + offset)
            .ok_or(Error::DxilMalformed("unterminated function definition"))?;
        Ok((start_line, end_line))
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

pub struct SignatureElement {
    pub sig_id: u32,
    pub name: String,
    pub node: u32,
    pub fields: Vec<String>,
}

pub(crate) fn metadata_string(token: &str) -> Option<&str> {
    let inner = token.strip_prefix("!\"")?.strip_suffix('"')?;
    Some(inner)
}

pub(crate) fn parse_tagged_u32(token: &str) -> Option<u32> {
    token.split_whitespace().nth(1)?.parse().ok()
}

fn parse_register_count(token: &str) -> Option<u32> {
    let value = token.split_whitespace().nth(1)?;
    match value.parse::<i64>() {
        Ok(count) if count < 0 => Some(u32::MAX),
        Ok(count) => u32::try_from(count).ok(),
        Err(_) => value.parse().ok(),
    }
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

pub(crate) fn shader_kind_stage(kind: u32) -> Option<TraceStage> {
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

pub(crate) fn matching_delimiter(
    bytes: &[u8],
    open_index: usize,
    open: u8,
    close: u8,
) -> Option<usize> {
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
        "bfloat" | "bf16" => IrType::BFloat,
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

pub(crate) fn renumber_numbers(text: &str, mapping: &BTreeMap<u32, u32>) -> String {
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

pub(crate) fn label_comment_number(trimmed: &str) -> Option<u32> {
    let rest = trimmed.strip_prefix("; <label>:")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn replace_label_comment_number(line: &str, number: u32) -> String {
    let indent = &line[..line.len() - line.trim_start().len()];
    let Some(rest) = line.trim_start().strip_prefix("; <label>:") else {
        return line.to_owned();
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    format!("{indent}; <label>:{number}{}", &rest[digits..])
}

pub(crate) fn renumber_body(body: &mut [String]) -> BTreeMap<u32, u32> {
    let mut mapping = BTreeMap::new();
    let mut next = 1u32;
    for line in body.iter() {
        let trimmed = line.trim_start();
        if let Some(number) = label_comment_number(trimmed) {
            mapping.entry(number).or_insert_with(|| {
                let assigned = next;
                next += 1;
                assigned
            });
        } else if trimmed.starts_with("; No predecessors!") {
            next += 1;
        } else if trimmed.starts_with('%')
            && let Some((result, _)) = trimmed.split_once(" = ")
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
        for line in body.iter_mut() {
            if let Some(number) = label_comment_number(line.trim_start())
                && let Some(new) = mapping.get(&number)
            {
                *line = replace_label_comment_number(line, *new);
            }
            *line = renumber_numbers(line, &mapping);
        }
    }
    mapping
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renumber_body_reserves_slots_for_unreachable_blocks() {
        let mut body = vec![
            "  %1 = alloca i32".to_owned(),
            "  %ob.px = call float @dx.op.loadInput.f32(i32 4, i32 0, i32 0, i8 0, i32 undef)"
                .to_owned(),
            "  br label %2".to_owned(),
            "; <label>:2                                       ; preds = %0".to_owned(),
            "  br label %4".to_owned(),
            "                                                  ; No predecessors!".to_owned(),
            "  br label %2".to_owned(),
            "; <label>:4                                       ; preds = %2".to_owned(),
            "  %5 = phi float [ 0.0, %3 ]".to_owned(),
        ];
        renumber_body(&mut body);
        assert_eq!(
            body[3],
            "; <label>:2                                       ; preds = %0"
        );
        assert_eq!(
            body[7],
            "; <label>:4                                       ; preds = %2"
        );
        assert_eq!(body[8], "  %5 = phi float [ 0.0, %3 ]");
        assert_eq!(body[0], "  %1 = alloca i32");
    }
}
