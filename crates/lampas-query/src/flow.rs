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

impl Flow {
    pub fn candidate_events(&self) -> Vec<u32> {
        let mut events = std::collections::BTreeSet::new();
        events.insert(self.event);
        for edge in self.upstream.iter().chain(self.downstream.iter()) {
            events.insert(edge.from);
            events.insert(edge.to);
        }
        events.into_iter().collect()
    }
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
