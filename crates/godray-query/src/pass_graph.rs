use std::collections::BTreeMap;
use std::fmt::Write as _;

use godray_core::ObjectId;
use serde::Serialize;

use crate::adapter::format::quote;
use crate::frame::{Access, Event, EventKind, Frame};
use crate::view::PassesView;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PassGraphNode {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<u32>,
    pub kind: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_event: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PassGraphEdge {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_event: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_event: Option<u32>,
    #[serde(serialize_with = "crate::serde_support::object_id")]
    pub resource: ObjectId,
    pub access: Access,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnusedTarget {
    #[serde(serialize_with = "crate::serde_support::object_id")]
    pub resource: ObjectId,
    pub kind: String,
    pub name: String,
    pub event: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass_event: Option<u32>,
    pub access: Access,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PassGraph {
    pub frame: u32,
    pub nodes: Vec<PassGraphNode>,
    pub edges: Vec<PassGraphEdge>,
    pub unused: Vec<UnusedTarget>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnusedTargets {
    pub frame: u32,
    pub targets: Vec<UnusedTarget>,
}

struct Writer {
    event: u32,
    pass: Option<u32>,
    access: Access,
    consumed: bool,
}

fn ignored(event: &Event) -> bool {
    matches!(
        event.kind,
        EventKind::State
            | EventKind::Barrier
            | EventKind::Marker
            | EventKind::Query
            | EventKind::Present
    )
}

fn combine(left: Access, right: Access) -> Access {
    let read = matches!(left, Access::Read | Access::ReadWrite)
        || matches!(right, Access::Read | Access::ReadWrite);
    let write = matches!(left, Access::Write | Access::ReadWrite)
        || matches!(right, Access::Write | Access::ReadWrite);
    match (read, write) {
        (true, true) => Access::ReadWrite,
        (true, false) => Access::Read,
        (false, true) => Access::Write,
        (false, false) => Access::State,
    }
}

struct Scope {
    begin: u32,
    end: u32,
    event: u32,
}

fn scope_for(scopes: &[Scope], event: u32) -> Option<u32> {
    scopes
        .iter()
        .filter(|scope| scope.begin <= event && event <= scope.end)
        .max_by_key(|scope| (scope.begin, std::cmp::Reverse(scope.end)))
        .map(|scope| scope.event)
}

fn insert_edge(
    edges: &mut BTreeMap<(Option<u32>, Option<u32>, ObjectId), Access>,
    from: Option<u32>,
    to: Option<u32>,
    resource: ObjectId,
    access: Access,
) {
    edges
        .entry((from, to, resource))
        .and_modify(|existing| *existing = combine(*existing, access))
        .or_insert(access);
}

fn record_edges(
    accesses: &[crate::ResourceAccess],
    event_id: u32,
    pass: Option<u32>,
    writers: &mut BTreeMap<ObjectId, Writer>,
    edges: &mut BTreeMap<(Option<u32>, Option<u32>, ObjectId), Access>,
    outside_used: &mut bool,
    closing: bool,
) {
    for entry in accesses {
        let access = entry.access;
        if access == Access::State || entry.resource.is_none() {
            continue;
        }
        if pass.is_none() {
            *outside_used = true;
        }
        let resource = entry.resource;
        let reading = matches!(access, Access::Read | Access::ReadWrite);
        let writing = access.is_write();
        if reading && let Some(previous) = writers.get_mut(&resource) {
            previous.consumed = true;
            if previous.pass != pass {
                insert_edge(&mut *edges, previous.pass, pass, resource, access);
            }
        }
        if writing {
            writers.insert(
                resource,
                Writer {
                    event: event_id,
                    pass,
                    access,
                    consumed: closing && reading,
                },
            );
        }
    }
}

fn analyze(frame: &Frame, passes: &PassesView) -> PassGraph {
    let scopes: Vec<Scope> = passes
        .passes
        .iter()
        .map(|pass| {
            let end = pass.end_event.unwrap_or(pass.event).max(pass.event);
            Scope {
                begin: pass.event,
                end,
                event: pass.event,
            }
        })
        .collect();
    let mut writers: BTreeMap<ObjectId, Writer> = BTreeMap::new();
    let mut edges: BTreeMap<(Option<u32>, Option<u32>, ObjectId), Access> = BTreeMap::new();
    let mut outside_used = false;
    let mut close_boundaries: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, event) in frame.events.iter().enumerate() {
        if event.close_accesses.is_empty() {
            continue;
        }
        let depth = event.depth.unwrap_or(0);
        let end = frame.events[index + 1..]
            .iter()
            .position(|candidate| candidate.depth.unwrap_or(0) <= depth)
            .map_or(frame.events.len(), |offset| index + 1 + offset);
        close_boundaries.entry(end).or_default().push(index);
    }
    for entries in close_boundaries.values_mut() {
        entries.sort_by_key(|index| std::cmp::Reverse(frame.events[*index].depth.unwrap_or(0)));
    }
    let flush_closing = |index: usize,
                         writers: &mut BTreeMap<ObjectId, Writer>,
                         edges: &mut BTreeMap<(Option<u32>, Option<u32>, ObjectId), Access>,
                         outside_used: &mut bool| {
        let Some(closing) = close_boundaries.get(&index) else {
            return;
        };
        for &closing_index in closing {
            let closing = &frame.events[closing_index];
            let pass = scope_for(&scopes, closing.id);
            record_edges(
                &closing.close_accesses,
                closing.id,
                pass,
                writers,
                edges,
                outside_used,
                true,
            );
        }
    };
    for (index, event) in frame.events.iter().enumerate() {
        flush_closing(index, &mut writers, &mut edges, &mut outside_used);
        if ignored(event) {
            continue;
        }
        let pass = scope_for(&scopes, event.id);
        if event.kind == EventKind::Discard {
            for access in &event.accesses {
                if access.access.is_write()
                    && let Some(previous) = writers.get_mut(&access.resource)
                {
                    previous.consumed = true;
                }
            }
            continue;
        }
        record_edges(
            &event.accesses,
            event.id,
            pass,
            &mut writers,
            &mut edges,
            &mut outside_used,
            false,
        );
    }
    flush_closing(
        frame.events.len(),
        &mut writers,
        &mut edges,
        &mut outside_used,
    );
    let mut nodes = Vec::with_capacity(passes.passes.len() + 1);
    for (index, pass) in passes.passes.iter().enumerate() {
        nodes.push(PassGraphNode {
            pass_index: Some(index),
            event: Some(pass.event),
            kind: pass.kind.to_owned(),
            label: pass.label.clone(),
            end_event: pass.end_event,
        });
    }
    let mut unused = Vec::new();
    for (&resource, writer) in &writers {
        if writer.consumed || frame.presented == Some(resource) {
            continue;
        }
        let info = frame.resources.get(&resource);
        if let Some(info) = info {
            let target =
                info.kind == "image" || info.kind == "buffer" || info.kind.starts_with("texture");
            if !target
                || info
                    .pixel
                    .as_ref()
                    .is_some_and(|pixel| pixel.format.is_depth())
            {
                continue;
            }
        }
        unused.push(UnusedTarget {
            resource,
            kind: info.map_or_else(|| "resource".to_owned(), |info| info.kind.clone()),
            name: info.map_or_else(String::new, |info| info.name.clone()),
            event: writer.event,
            pass_event: writer.pass,
            access: writer.access,
        });
    }
    unused.sort_by_key(|target| target.resource);
    for target in &unused {
        if target.pass_event.is_none() {
            outside_used = true;
        }
    }
    if outside_used
        || edges
            .keys()
            .any(|(from, to, _)| from.is_none() || to.is_none())
    {
        nodes.push(PassGraphNode {
            pass_index: None,
            event: None,
            kind: "outside".to_owned(),
            label: "outside render passes".to_owned(),
            end_event: None,
        });
    }
    let edges = edges
        .into_iter()
        .map(|((from, to, resource), access)| PassGraphEdge {
            from_event: from,
            to_event: to,
            resource,
            access,
        })
        .collect();
    PassGraph {
        frame: frame.frame,
        nodes,
        edges,
        unused,
    }
}

pub fn pass_graph(frame: &Frame, passes: &PassesView) -> PassGraph {
    analyze(frame, passes)
}

pub fn unused_targets(frame: &Frame, passes: &PassesView) -> UnusedTargets {
    let graph = analyze(frame, passes);
    UnusedTargets {
        frame: graph.frame,
        targets: graph.unused,
    }
}

fn endpoint_text(endpoint: Option<u32>) -> String {
    endpoint.map_or_else(|| "outside".to_owned(), |event| event.to_string())
}

fn node_ref(node: &PassGraphNode) -> String {
    node.event
        .map_or_else(|| "outside".to_owned(), |event| format!("n{event}"))
}

fn node_label(node: &PassGraphNode) -> String {
    match node.pass_index {
        Some(index) => format!("pass {index} {} {}", node.kind, quote(&node.label)),
        None => "outside render passes".to_owned(),
    }
}

pub fn pass_graph_text(graph: &PassGraph) -> String {
    let pass_count = graph
        .nodes
        .iter()
        .filter(|node| node.pass_index.is_some())
        .count();
    let mut out = format!(
        "pass-graph frame={} passes={} edges={} unused={}\n",
        graph.frame,
        pass_count,
        graph.edges.len(),
        graph.unused.len()
    );
    for node in &graph.nodes {
        match (node.pass_index, node.event) {
            (Some(index), Some(event)) => {
                let _ = write!(out, "node event={event} kind={} index={index}", node.kind);
            }
            _ => {
                let _ = write!(out, "node kind={}", node.kind);
            }
        }
        if let Some(end) = node.end_event {
            let _ = write!(out, " end={end}");
        }
        let _ = writeln!(out, " label={}", quote(&node.label));
    }
    for edge in &graph.edges {
        let _ = writeln!(
            out,
            "edge from={} to={} resource={} access={}",
            endpoint_text(edge.from_event),
            endpoint_text(edge.to_event),
            edge.resource.raw(),
            edge.access.name()
        );
    }
    for target in &graph.unused {
        let _ = write!(
            out,
            "unused resource={} kind={} name={} event={} access={}",
            target.resource.raw(),
            target.kind,
            quote(&target.name),
            target.event,
            target.access.name()
        );
        if let Some(pass) = target.pass_event {
            let _ = write!(out, " pass={pass}");
        }
        out.push('\n');
    }
    out
}

fn dot_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' | '"' => {
                out.push('\\');
                out.push(character);
            }
            '\n' => out.push_str("\\n"),
            _ => out.push(character),
        }
    }
    out
}

fn endpoint_node(endpoint: Option<u32>) -> String {
    endpoint.map_or_else(|| "outside".to_owned(), |event| format!("n{event}"))
}

pub fn pass_graph_dot(graph: &PassGraph) -> String {
    let mut out = format!("digraph frame_{} {{\n", graph.frame);
    out.push_str("  node [shape=box];\n");
    for node in &graph.nodes {
        let _ = writeln!(
            out,
            "  {} [label=\"{}\"];",
            node_ref(node),
            dot_escape(&node_label(node))
        );
    }
    for edge in &graph.edges {
        let _ = writeln!(
            out,
            "  {} -> {} [label=\"resource {} {}\"];",
            endpoint_node(edge.from_event),
            endpoint_node(edge.to_event),
            edge.resource.raw(),
            edge.access.name()
        );
    }
    for target in &graph.unused {
        let name = if target.name.is_empty() {
            "-".to_owned()
        } else {
            target.name.clone()
        };
        let _ = writeln!(
            out,
            "  u{} [shape=note,label=\"unused {} {} {}\"];",
            target.resource.raw(),
            target.resource.raw(),
            dot_escape(&target.kind),
            dot_escape(&name)
        );
        let _ = writeln!(
            out,
            "  {} -> u{} [style=dashed,label=\"unused write\"];",
            endpoint_node(target.pass_event),
            target.resource.raw()
        );
    }
    out.push_str("}\n");
    out
}

pub fn unused_text(unused: &UnusedTargets) -> String {
    let mut out = format!(
        "unused frame={} targets={}\n",
        unused.frame,
        unused.targets.len()
    );
    for target in &unused.targets {
        let _ = write!(
            out,
            "unused resource={} kind={} name={} event={} access={}",
            target.resource.raw(),
            target.kind,
            quote(&target.name),
            target.event,
            target.access.name()
        );
        if let Some(pass) = target.pass_event {
            let _ = write!(out, " pass={pass}");
        }
        out.push('\n');
    }
    out
}
