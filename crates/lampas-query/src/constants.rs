use std::fmt::Write as _;

use lampas_core::ObjectId;
use lampas_shader::LayoutType;

use crate::adapter::format::quote;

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
}

impl Eq for ConstantBinding {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Constants {
    pub frame: u32,
    pub event: u32,
    pub bindings: Vec<ConstantBinding>,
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
        out.push('\n');
        let (Some(bytes), Some(layout)) = (&binding.bytes, &binding.layout) else {
            continue;
        };
        if let LayoutType::Struct { members, .. } = layout {
            for member in members {
                let value = member.ty.decode_at(bytes, member.offset).render();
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
    out
}
