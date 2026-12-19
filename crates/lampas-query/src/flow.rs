use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, VecDeque};

use lampas_core::ObjectId;
use serde::Serialize;
use thiserror::Error;

use crate::frame::{Access, Frame};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FlowError {
    #[error("event {} is missing from the frame", .0)]
    MissingEvent(u32),
    #[error("resource {} is missing from the frame", .0.raw())]
    MissingResource(ObjectId),
    #[error("resource {} has no writer in the frame", .0.raw())]
    NoWriter(ObjectId),
}

#[derive(Clone, Debug, Serialize)]
pub struct FlowEdge {
    pub from: u32,
    pub to: u32,
    pub depth: u32,
    #[serde(serialize_with = "crate::serde_support::object_id")]
    pub resource: ObjectId,
    pub kind: String,
    pub name: String,
    pub access: Access,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<crate::ElementAccess>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<crate::AccessRange>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Flow {
    pub frame: u32,
    pub event: u32,
    pub kind: &'static str,
    pub command: String,
    pub upstream: Vec<FlowEdge>,
    pub downstream: Vec<FlowEdge>,
}

struct AccessIndex {
    writers: BTreeMap<ObjectId, Vec<usize>>,
    accesses: BTreeMap<ObjectId, Vec<(usize, Access)>>,
}

impl AccessIndex {
    fn build(frame: &Frame) -> Self {
        let mut writers: BTreeMap<ObjectId, Vec<usize>> = BTreeMap::new();
        let mut accesses: BTreeMap<ObjectId, Vec<(usize, Access)>> = BTreeMap::new();
        for (index, event) in frame.events.iter().enumerate() {
            for access in &event.accesses {
                accesses
                    .entry(access.resource)
                    .or_default()
                    .push((index, access.access));
                if access.access.is_write() {
                    writers.entry(access.resource).or_default().push(index);
                }
            }
        }
        Self { writers, accesses }
    }

    fn latest_writer_overlapping(
        &self,
        frame: &Frame,
        resource: ObjectId,
        before: usize,
        reader_ranges: &[crate::AccessRange],
    ) -> Option<usize> {
        let list = self.writers.get(&resource)?;
        let position = list.partition_point(|index| *index < before);
        for &writer in list[..position].iter().rev() {
            let writer_ranges = frame.events[writer]
                .dynamic_access(resource)
                .map_or(&[][..], |entry| entry.ranges.as_slice());
            if ranges_overlap(writer_ranges, reader_ranges) {
                return Some(writer);
            }
        }
        None
    }
}

fn ranges_overlap(left: &[crate::AccessRange], right: &[crate::AccessRange]) -> bool {
    if left.is_empty() || right.is_empty() {
        return true;
    }
    left.iter().any(|left| {
        let left_end = if left.size == 0 {
            u64::MAX
        } else {
            left.offset.saturating_add(left.size)
        };
        right.iter().any(|right| {
            let right_end = if right.size == 0 {
                u64::MAX
            } else {
                right.offset.saturating_add(right.size)
            };
            left.offset < right_end && right.offset < left_end
        })
    })
}

fn edge_from_indices(
    frame: &Frame,
    from: usize,
    to: usize,
    depth: u32,
    resource: ObjectId,
    access: Access,
) -> FlowEdge {
    let info = frame.resources.get(&resource);
    let dynamic = frame.events[to].dynamic_access(resource);
    FlowEdge {
        from: frame.events[from].id,
        to: frame.events[to].id,
        depth,
        resource,
        kind: info.map_or_else(|| "-".to_owned(), |info| info.kind.clone()),
        name: info.map_or_else(String::new, |info| info.name.clone()),
        access,
        elements: dynamic
            .map(|entry| entry.elements.clone())
            .unwrap_or_default(),
        ranges: dynamic
            .map(|entry| entry.ranges.clone())
            .unwrap_or_default(),
    }
}

fn insert_edge(
    edges: &mut BTreeMap<(usize, usize, ObjectId), FlowEdge>,
    edge: FlowEdge,
    from: usize,
    to: usize,
) {
    let key = (from, to, edge.resource);
    let depth = edge.depth;
    match edges.entry(key) {
        Entry::Occupied(mut existing) => {
            if depth < existing.get().depth {
                existing.get_mut().depth = depth;
            }
        }
        Entry::Vacant(slot) => {
            slot.insert(edge);
        }
    }
}

fn finish_edges(edges: BTreeMap<(usize, usize, ObjectId), FlowEdge>) -> Vec<FlowEdge> {
    let mut edges: Vec<FlowEdge> = edges.into_values().collect();
    edges.sort_by_key(|edge| (edge.depth, edge.from, edge.to, edge.resource.raw()));
    edges
}

fn upstream(frame: &Frame, target: usize, limit: u32, index: &AccessIndex) -> Vec<FlowEdge> {
    let mut distance: Vec<Option<u32>> = vec![None; frame.events.len()];
    distance[target] = Some(0);
    let mut queue = VecDeque::from([target]);
    let mut edges = BTreeMap::new();
    while let Some(current) = queue.pop_front() {
        let depth = distance[current].unwrap_or(0);
        if depth >= limit {
            continue;
        }
        for access in &frame.events[current].accesses {
            if !matches!(access.access, Access::Read | Access::ReadWrite) {
                continue;
            }
            let reader_ranges = frame.events[current]
                .dynamic_access(access.resource)
                .map_or(&[][..], |entry| entry.ranges.as_slice());
            let Some(writer) =
                index.latest_writer_overlapping(frame, access.resource, current, reader_ranges)
            else {
                continue;
            };
            let next_depth = depth + 1;
            let edge = edge_from_indices(
                frame,
                writer,
                current,
                next_depth,
                access.resource,
                access.access,
            );
            insert_edge(&mut edges, edge, writer, current);
            if distance[writer].is_none() {
                distance[writer] = Some(next_depth);
                queue.push_back(writer);
            }
        }
    }
    finish_edges(edges)
}

fn downstream(frame: &Frame, target: usize, limit: u32, index: &AccessIndex) -> Vec<FlowEdge> {
    let mut distance: Vec<Option<u32>> = vec![None; frame.events.len()];
    distance[target] = Some(0);
    let mut queue = VecDeque::from([target]);
    let mut edges = BTreeMap::new();
    while let Some(current) = queue.pop_front() {
        let depth = distance[current].unwrap_or(0);
        if depth >= limit {
            continue;
        }
        for access in &frame.events[current].accesses {
            if !access.access.is_write() {
                continue;
            }
            let Some(list) = index.accesses.get(&access.resource) else {
                continue;
            };
            let writer_ranges = frame.events[current]
                .dynamic_access(access.resource)
                .map_or(&[][..], |entry| entry.ranges.as_slice());
            let start = list.partition_point(|(event, _)| *event <= current);
            for &(consumer, consumer_access) in &list[start..] {
                match consumer_access {
                    Access::State => continue,
                    Access::Read | Access::ReadWrite => {
                        let consumer_ranges = frame.events[consumer]
                            .dynamic_access(access.resource)
                            .map_or(&[][..], |entry| entry.ranges.as_slice());
                        if !ranges_overlap(writer_ranges, consumer_ranges) {
                            continue;
                        }
                        let next_depth = depth + 1;
                        let edge = edge_from_indices(
                            frame,
                            current,
                            consumer,
                            next_depth,
                            access.resource,
                            consumer_access,
                        );
                        insert_edge(&mut edges, edge, current, consumer);
                        if distance[consumer].is_none() {
                            distance[consumer] = Some(next_depth);
                            queue.push_back(consumer);
                        }
                        if consumer_access == Access::ReadWrite {
                            break;
                        }
                    }
                    Access::Write => break,
                }
            }
        }
    }
    finish_edges(edges)
}

fn build_flow(frame: &Frame, target: usize, depth: u32, index: &AccessIndex) -> Flow {
    Flow {
        frame: frame.frame,
        event: frame.events[target].id,
        kind: frame.events[target].kind.name(),
        command: frame.events[target].label.clone(),
        upstream: upstream(frame, target, depth, index),
        downstream: downstream(frame, target, depth, index),
    }
}

pub fn flow(frame: &Frame, event: u32, depth: u32) -> Result<Flow, FlowError> {
    let target = frame
        .events
        .iter()
        .position(|candidate| candidate.id == event)
        .ok_or(FlowError::MissingEvent(event))?;
    let index = AccessIndex::build(frame);
    Ok(build_flow(frame, target, depth, &index))
}

pub fn flow_resource(frame: &Frame, resource: ObjectId, depth: u32) -> Result<Flow, FlowError> {
    if !frame.resources.contains_key(&resource) {
        return Err(FlowError::MissingResource(resource));
    }
    let index = AccessIndex::build(frame);
    let writer = index
        .writers
        .get(&resource)
        .and_then(|writers| writers.last().copied())
        .ok_or(FlowError::NoWriter(resource))?;
    Ok(build_flow(frame, writer, depth, &index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Event, EventKind, ResourceAccess, ResourceInfo};

    fn id(raw: u32) -> ObjectId {
        ObjectId::from_raw(raw)
    }

    fn event(id_value: u32, kind: EventKind, label: &str, accesses: &[(u32, Access)]) -> Event {
        Event::new(id_value, kind, label.to_owned()).with_accesses(
            accesses
                .iter()
                .map(|(resource, access)| ResourceAccess {
                    resource: id(*resource),
                    access: *access,
                })
                .collect(),
        )
    }

    fn frame(events: Vec<Event>) -> Frame {
        let mut resources = BTreeMap::new();
        for (id_value, kind, name) in [
            (1, "buffer", "scene"),
            (2, "texture", "gbuffer"),
            (3, "texture", "color"),
            (4, "buffer", "indirect"),
        ] {
            let mut info = ResourceInfo::buffer(id(id_value), name.to_owned());
            info.kind = kind.to_owned();
            resources.insert(id(id_value), info);
        }
        Frame {
            frame: 2,
            events,
            resources,
            presented: Some(id(3)),
        }
    }

    #[test]
    fn traces_transitive_producers_and_consumers_with_depth() {
        let frame = frame(vec![
            event(1, EventKind::Clear, "clear", &[(1, Access::Write)]),
            event(
                2,
                EventKind::Dispatch,
                "dispatch",
                &[(1, Access::Read), (2, Access::Write)],
            ),
            event(
                3,
                EventKind::Draw,
                "draw",
                &[(2, Access::Read), (3, Access::Write)],
            ),
            event(4, EventKind::Draw, "consumer", &[(2, Access::Read)]),
            event(5, EventKind::Copy, "copy", &[(3, Access::Read)]),
        ]);
        let result = flow(&frame, 4, 8).unwrap();
        assert_eq!(result.frame, 2);
        assert_eq!(result.kind, "draw");
        assert_eq!(result.command, "consumer");
        assert_eq!(result.upstream.len(), 2);
        assert_eq!((result.upstream[0].from, result.upstream[0].to), (2, 4));
        assert_eq!(result.upstream[0].depth, 1);
        assert_eq!(result.upstream[0].resource, id(2));
        assert_eq!(result.upstream[0].kind, "texture");
        assert_eq!(result.upstream[0].name, "gbuffer");
        assert_eq!(result.upstream[0].access, Access::Read);
        assert_eq!((result.upstream[1].from, result.upstream[1].to), (1, 2));
        assert_eq!(result.upstream[1].depth, 2);
        assert!(result.downstream.is_empty());

        let result = flow(&frame, 2, 8).unwrap();
        let edges: Vec<(u32, u32, u32, ObjectId)> = result
            .downstream
            .iter()
            .map(|edge| (edge.from, edge.to, edge.depth, edge.resource))
            .collect();
        assert_eq!(
            edges,
            vec![(2, 3, 1, id(2)), (2, 4, 1, id(2)), (3, 5, 2, id(3)),]
        );
        assert_eq!(
            result
                .upstream
                .iter()
                .map(|edge| (edge.from, edge.to, edge.depth))
                .collect::<Vec<_>>(),
            vec![(1, 2, 1)]
        );

        let limited = flow(&frame, 4, 1).unwrap();
        assert_eq!(
            limited
                .upstream
                .iter()
                .map(|edge| (edge.from, edge.to, edge.depth))
                .collect::<Vec<_>>(),
            vec![(2, 4, 1)]
        );

        let by_resource = flow_resource(&frame, id(2), 1).unwrap();
        assert_eq!(by_resource.event, 2);
        assert_eq!(
            by_resource
                .upstream
                .iter()
                .map(|edge| (edge.from, edge.to))
                .collect::<Vec<_>>(),
            vec![(1, 2)]
        );
        assert_eq!(
            by_resource
                .downstream
                .iter()
                .map(|edge| (edge.from, edge.to))
                .collect::<Vec<_>>(),
            vec![(2, 3), (2, 4)]
        );
        assert_eq!(
            flow_resource(&frame, id(4), 8).unwrap_err(),
            FlowError::NoWriter(id(4))
        );
        assert_eq!(
            flow_resource(&frame, id(99), 8).unwrap_err(),
            FlowError::MissingResource(id(99))
        );
    }

    fn scalar_range_event(
        id_value: u32,
        kind: EventKind,
        access: Access,
        offset: u64,
        size: u64,
    ) -> Event {
        let resource = id(1);
        let mut event = Event::new(id_value, kind, format!("event {id_value}"))
            .with_accesses(vec![ResourceAccess { resource, access }]);
        event.dynamic.push(crate::ResourceDynamicAccess {
            resource,
            access,
            elements: Vec::new(),
            ranges: vec![crate::AccessRange {
                offset,
                size,
                access,
            }],
        });
        event
    }

    #[test]
    fn flow_refines_dependencies_by_dynamic_byte_ranges() {
        let frame = frame(vec![
            scalar_range_event(1, EventKind::Clear, Access::Write, 0, 4),
            scalar_range_event(2, EventKind::Draw, Access::Read, 100, 4),
            scalar_range_event(3, EventKind::Draw, Access::Read, 0, 4),
            scalar_range_event(4, EventKind::Copy, Access::Write, 100, 4),
        ]);
        let reader = flow(&frame, 2, 8).unwrap();
        assert!(reader.upstream.is_empty());
        let consumer = flow(&frame, 3, 8).unwrap();
        assert_eq!(
            consumer
                .upstream
                .iter()
                .map(|edge| (edge.from, edge.to, edge.resource, edge.ranges[0].offset))
                .collect::<Vec<_>>(),
            vec![(1, 3, id(1), 0)]
        );
        let writer = flow(&frame, 1, 8).unwrap();
        assert_eq!(
            writer
                .downstream
                .iter()
                .map(|edge| (edge.from, edge.to, edge.resource))
                .collect::<Vec<_>>(),
            vec![(1, 3, id(1))]
        );
    }

    #[test]
    fn stops_downstream_at_overwrite_and_follows_read_write_handoff() {
        let frame = frame(vec![
            event(1, EventKind::Clear, "write", &[(1, Access::Write)]),
            event(2, EventKind::Draw, "read", &[(1, Access::Read)]),
            event(3, EventKind::Draw, "read-write", &[(1, Access::ReadWrite)]),
            event(4, EventKind::Draw, "after", &[(1, Access::Read)]),
        ]);
        let result = flow(&frame, 1, 8).unwrap();
        assert_eq!(
            result
                .downstream
                .iter()
                .map(|edge| (edge.from, edge.to, edge.depth, edge.access))
                .collect::<Vec<_>>(),
            vec![
                (1, 2, 1, Access::Read),
                (1, 3, 1, Access::ReadWrite),
                (3, 4, 2, Access::Read),
            ]
        );
        let result = flow(&frame, 3, 8).unwrap();
        assert_eq!(
            result
                .upstream
                .iter()
                .map(|edge| (edge.from, edge.to, edge.access))
                .collect::<Vec<_>>(),
            vec![(1, 3, Access::ReadWrite)]
        );
        assert_eq!(
            result
                .downstream
                .iter()
                .map(|edge| (edge.from, edge.to, edge.access))
                .collect::<Vec<_>>(),
            vec![(3, 4, Access::Read)]
        );
        assert!(matches!(
            flow(&frame, 99, 8),
            Err(FlowError::MissingEvent(99))
        ));
    }
}
