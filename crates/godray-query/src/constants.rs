use std::fmt::Write as _;

use godray_core::ObjectId;
use godray_shader::LayoutType;
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use crate::adapter::format::quote;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConstantWindow {
    pub requested: u64,
    pub effective: u64,
    pub short: bool,
}

pub fn constant_window(
    layout: &LayoutType,
    offset: u64,
    limit: u64,
    requested: Option<u64>,
) -> ConstantWindow {
    let available = limit.saturating_sub(offset);
    let base = u64::from(layout.size());
    let runtime = layout.has_runtime_array();
    let requested = match (runtime, requested) {
        (true, None) => available,
        (_, Some(requested)) => requested,
        (false, None) => base,
    };
    let effective = requested.min(available);
    let short = effective < requested || (runtime && available < base);
    ConstantWindow {
        requested,
        effective,
        short,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstantKind {
    ConstantBuffer,
    PushConstant,
    RootConstants,
    Inline,
}

impl ConstantKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::ConstantBuffer => "constantBuffer",
            Self::PushConstant => "pushConstant",
            Self::RootConstants => "rootConstants",
            Self::Inline => "inline",
        }
    }
}

impl Serialize for ConstantKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConstantBinding {
    pub stage: String,
    pub node: Option<String>,
    pub kind: ConstantKind,
    pub set: Option<u32>,
    pub binding: Option<u32>,
    pub bank: Option<u32>,
    pub name: String,
    pub resource: Option<ObjectId>,
    pub offset: u64,
    pub size: u64,
    pub layout: Option<LayoutType>,
    pub bytes: Option<Vec<u8>>,
    pub issue: Option<String>,
    pub access: Option<crate::BindingAccess>,
}

impl Eq for ConstantBinding {}

#[derive(Clone, Debug, Serialize)]
struct ConstantValueView {
    path: String,
    offset: u32,
    #[serde(rename = "type")]
    type_name: String,
    value: String,
    inferred: bool,
    node: Option<String>,
}

fn value_views(binding: &ConstantBinding) -> Vec<ConstantValueView> {
    let (Some(bytes), Some(layout)) = (&binding.bytes, &binding.layout) else {
        return Vec::new();
    };
    if let LayoutType::Struct { members, .. } = layout {
        return members
            .iter()
            .map(|member| ConstantValueView {
                path: member.name.clone(),
                offset: member.offset,
                type_name: member.ty.type_name(),
                value: match member.origin.is_inferred() {
                    true => member.ty.decode_inferred_at(bytes, member.offset).render(),
                    false => member.ty.decode_at(bytes, member.offset).render(),
                },
                inferred: member.origin.is_inferred(),
                node: binding.node.clone(),
            })
            .collect();
    }
    vec![ConstantValueView {
        path: "value".to_owned(),
        offset: 0,
        type_name: layout.type_name(),
        value: layout.decode(bytes).render(),
        inferred: false,
        node: binding.node.clone(),
    }]
}

impl Serialize for ConstantBinding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let values = value_views(self);
        let mut state = serializer.serialize_struct("ConstantBinding", 14)?;
        state.serialize_field("stage", &self.stage)?;
        state.serialize_field("node", &self.node)?;
        state.serialize_field("kind", &self.kind)?;
        state.serialize_field("set", &self.set)?;
        state.serialize_field("binding", &self.binding)?;
        state.serialize_field("bank", &self.bank)?;
        state.serialize_field("name", &self.name)?;
        state.serialize_field("resource", &self.resource.map(|resource| resource.raw()))?;
        state.serialize_field("offset", &self.offset)?;
        state.serialize_field("size", &self.size)?;
        state.serialize_field("issue", &self.issue)?;
        state.serialize_field("access", &self.access)?;
        state.serialize_field("values", &values)?;
        state.end()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConstantElementAccess {
    pub stage: String,
    pub set: u32,
    pub binding: u32,
    pub element: u32,
    pub access: crate::BindingAccess,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Constants {
    pub frame: u32,
    pub event: u32,
    pub bindings: Vec<ConstantBinding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<ConstantElementAccess>,
}

pub fn constants_text(constants: &Constants) -> String {
    let mut out = format!(
        "event {} frame {} constants {}\n",
        constants.event,
        constants.frame,
        constants.bindings.len()
    );
    for binding in &constants.bindings {
        let _ = write!(
            out,
            "constant stage={} kind={} name={} offset={} size={}",
            quote(&binding.stage),
            binding.kind.name(),
            quote(&binding.name),
            binding.offset,
            binding.size
        );
        if let Some(node) = &binding.node {
            let _ = write!(out, " node={}", quote(node));
        }
        if let Some(set) = binding.set {
            let _ = write!(out, " set={set}");
        }
        if let Some(slot) = binding.binding {
            let _ = write!(out, " binding={slot}");
        }
        if let Some(bank) = binding.bank {
            let _ = write!(out, " bank={bank}");
        }
        if let Some(resource) = binding.resource {
            let _ = write!(out, " resource={}", resource.raw());
        }
        if let Some(issue) = &binding.issue {
            let _ = write!(out, " issue={}", quote(issue));
        }
        if let Some(access) = binding.access {
            let _ = write!(out, " access={}", access.name());
        }
        out.push('\n');
        if binding.access == Some(crate::BindingAccess::Unused) {
            continue;
        }
        let (Some(bytes), Some(layout)) = (&binding.bytes, &binding.layout) else {
            continue;
        };
        if let LayoutType::Struct { members, .. } = layout {
            for member in members {
                let value = match member.origin.is_inferred() {
                    true => member.ty.decode_inferred_at(bytes, member.offset).render(),
                    false => member.ty.decode_at(bytes, member.offset).render(),
                };
                let _ = write!(
                    out,
                    "value stage={} kind={} path={} offset={} type={} value={}",
                    quote(&binding.stage),
                    binding.kind.name(),
                    quote(&member.name),
                    member.offset,
                    quote(&member.ty.type_name()),
                    value
                );
                if let Some(node) = &binding.node {
                    let _ = write!(out, " node={}", quote(node));
                }
                if member.origin.is_inferred() {
                    out.push_str(" inferred=1");
                }
                out.push('\n');
            }
        } else {
            let value = layout.decode(bytes).render();
            let _ = write!(
                out,
                "value stage={} kind={} path=\"value\" offset=0 type={} value={}",
                quote(&binding.stage),
                binding.kind.name(),
                quote(&layout.type_name()),
                value
            );
            if let Some(node) = &binding.node {
                let _ = write!(out, " node={}", quote(node));
            }
            out.push('\n');
        }
    }
    for element in &constants.elements {
        let _ = writeln!(
            out,
            "element stage={} set={} binding={} element={} access={}",
            quote(&element.stage),
            element.set,
            element.binding,
            element.element,
            element.access.name()
        );
    }
    out
}
