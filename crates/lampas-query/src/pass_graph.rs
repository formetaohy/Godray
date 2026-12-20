use std::collections::BTreeMap;
use std::fmt::Write as _;

use lampas_core::ObjectId;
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
    for event in &frame.events {
        if ignored(event) {
            continue;
        }
        let pass = scope_for(&scopes, event.id);
        for access in &event.accesses {
            if access.access == Access::State {
                continue;
            }
            if pass.is_none() {
                outside_used = true;
            }
            let reading = matches!(access.access, Access::Read | Access::ReadWrite);
            let writing = access.access.is_write();
            if reading && let Some(previous) = writers.get_mut(&access.resource) {
                previous.consumed = true;
                if previous.pass != pass {
                    insert_edge(
                        &mut edges,
                        previous.pass,
                        pass,
                        access.resource,
                        access.access,
                    );
                }
            }
            if writing {
                writers.insert(
                    access.resource,
                    Writer {
                        event: event.id,
                        pass,
                        access: access.access,
                        consumed: false,
                    },
                );
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::ResourceAccess;
    use crate::view::{PassView, PassesView};

    fn object_id(raw: u32) -> ObjectId {
        ObjectId::from_raw(raw)
    }

    fn event(id: u32, kind: EventKind, label: &str, accesses: &[(u32, Access)]) -> Event {
        Event::new(id, kind, label.to_owned()).with_accesses(
            accesses
                .iter()
                .map(|&(resource, access)| ResourceAccess {
                    resource: object_id(resource),
                    access,
                })
                .collect(),
        )
    }

    #[test]
    fn graph_tracks_pass_dependencies_and_unused_targets() {
        let mut frame = Frame {
            frame: 3,
            events: vec![
                event(1, EventKind::Copy, "upload", &[(10, Access::Write)]),
                event(
                    2,
                    EventKind::Draw,
                    "main",
                    &[(10, Access::Read), (11, Access::Write), (12, Access::Write)],
                ),
                event(
                    3,
                    EventKind::Draw,
                    "post",
                    &[(11, Access::Read), (13, Access::Write)],
                ),
                event(4, EventKind::Present, "present", &[(13, Access::Read)]),
            ],
            ..Frame::default()
        };
        frame.presented = Some(object_id(13));
        frame.resources.insert(
            object_id(12),
            crate::ResourceInfo::buffer(object_id(12), "scratch".to_owned()),
        );
        let passes = PassesView {
            frame: 3,
            passes: vec![
                PassView::new(2, "derived", "main").with_depth(None),
                PassView::new(3, "derived", "post").with_depth(None),
            ],
        };
        let graph = pass_graph(&frame, &passes);
        assert_eq!(
            graph
                .edges
                .iter()
                .map(|edge| (
                    edge.from_event,
                    edge.to_event,
                    edge.resource.raw(),
                    edge.access
                ))
                .collect::<Vec<_>>(),
            vec![
                (None, Some(2), 10, Access::Read),
                (Some(2), Some(3), 11, Access::Read),
            ]
        );
        assert_eq!(graph.unused.len(), 1);
        assert_eq!(graph.unused[0].resource, object_id(12));
        assert_eq!(graph.unused[0].event, 2);
        assert_eq!(graph.unused[0].pass_event, Some(2));
        assert_eq!(graph.unused[0].kind, "buffer");
        assert_eq!(graph.unused[0].name, "scratch");
        assert!(graph.nodes.iter().any(|node| node.event.is_none()));
        let text = pass_graph_text(&graph);
        assert!(
            text.contains("edge from=outside to=2 resource=10 access=read"),
            "{text}"
        );
        assert!(
            text.contains(
                "unused resource=12 kind=buffer name=scratch event=2 access=write pass=2"
            ),
            "{text}"
        );
    }

    #[test]
    fn graph_handles_nested_passes_and_read_write_accesses() {
        let frame = Frame {
            frame: 0,
            events: vec![
                event(1, EventKind::Clear, "clear", &[(5, Access::Write)]),
                event(2, EventKind::Draw, "draw", &[(5, Access::ReadWrite)]),
                event(3, EventKind::Copy, "copy", &[(5, Access::Read)]),
            ],
            ..Frame::default()
        };
        let passes = PassesView {
            frame: 0,
            passes: vec![
                PassView {
                    end_event: Some(2),
                    ..PassView::new(1, "render-pass", "outer")
                },
                PassView {
                    end_event: Some(2),
                    ..PassView::new(2, "subpass", "inner")
                },
            ],
        };
        let graph = pass_graph(&frame, &passes);
        assert_eq!(
            graph
                .edges
                .iter()
                .map(|edge| (edge.from_event, edge.to_event, edge.resource.raw()))
                .collect::<Vec<_>>(),
            vec![(Some(1), Some(2), 5), (Some(2), None, 5)]
        );
        assert!(graph.unused.is_empty());
        assert_eq!(
            graph
                .nodes
                .iter()
                .map(|node| node.event)
                .collect::<Vec<_>>(),
            vec![Some(1), Some(2), None]
        );
    }

    #[test]
    fn graph_supports_zero_event_id_and_renders_dot() {
        let frame = Frame {
            frame: 1,
            events: vec![
                event(0, EventKind::State, "bind", &[(7, Access::Write)]),
                event(1, EventKind::Dispatch, "compute", &[(7, Access::Read)]),
            ],
            ..Frame::default()
        };
        let passes = PassesView {
            frame: 1,
            passes: vec![PassView::new(0, "derived", "compute")],
        };
        let graph = pass_graph(&frame, &passes);
        assert!(graph.edges.is_empty());
        assert!(graph.unused.is_empty());
        assert!(graph.nodes.iter().any(|node| node.event == Some(0)));
        let dot = pass_graph_dot(&graph);
        assert!(dot.starts_with("digraph frame_1 {\n"), "{dot}");
        assert!(dot.contains("n0 [label=\"pass 0 derived compute\"];"));
        let text = pass_graph_text(&graph);
        assert!(text.starts_with("pass-graph frame=1 passes=1 edges=0 unused=0\n"));
    }

    #[test]
    fn unused_targets_reads_presented_image_as_consumed() {
        let mut frame = Frame {
            frame: 1,
            events: vec![event(
                1,
                EventKind::Draw,
                "draw",
                &[(8, Access::Write), (9, Access::Write)],
            )],
            ..Frame::default()
        };
        frame.presented = Some(object_id(8));
        let passes = PassesView {
            frame: 1,
            passes: vec![PassView::new(1, "derived", "main")],
        };
        let unused = unused_targets(&frame, &passes);
        assert_eq!(unused.targets.len(), 1);
        assert_eq!(unused.targets[0].resource, object_id(9));
        assert!(
            unused_text(&unused)
                .contains("unused resource=9 kind=resource name=- event=1 access=write pass=1")
        );
    }
}
