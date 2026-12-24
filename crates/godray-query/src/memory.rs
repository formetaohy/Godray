use std::collections::BTreeMap;
use std::fmt::Write as _;

use godray_core::ObjectId;
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use crate::adapter::format::{bytes, quote};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryPlacement {
    Allocated { heap: ObjectId, offset: Option<u64> },
    Committed,
    Reserved,
    Unbound,
    Backed { resource: ObjectId, offset: u64 },
}

impl MemoryPlacement {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Allocated { .. } => "allocated",
            Self::Committed => "committed",
            Self::Reserved => "reserved",
            Self::Unbound => "unbound",
            Self::Backed { .. } => "backed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryResource {
    pub id: ObjectId,
    pub kind: String,
    pub name: String,
    pub bytes: Option<u64>,
    pub format: Option<String>,
    pub extent: Option<[u32; 3]>,
    pub placement: MemoryPlacement,
}

impl MemoryResource {
    pub fn new(
        id: ObjectId,
        kind: impl Into<String>,
        name: impl Into<String>,
        placement: MemoryPlacement,
    ) -> Self {
        Self {
            id,
            kind: kind.into(),
            name: name.into(),
            bytes: None,
            format: None,
            extent: None,
            placement,
        }
    }

    pub fn with_bytes(mut self, bytes: Option<u64>) -> Self {
        self.bytes = bytes;
        self
    }

    pub fn with_format(mut self, format: Option<String>) -> Self {
        self.format = format;
        self
    }

    pub fn with_extent(mut self, extent: Option<[u32; 3]>) -> Self {
        self.extent = extent;
        self
    }
}

impl Serialize for MemoryResource {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = 4;
        fields += usize::from(self.bytes.is_some());
        fields += usize::from(self.format.is_some());
        fields += usize::from(self.extent.is_some());
        fields += match &self.placement {
            MemoryPlacement::Allocated { offset, .. } => 1 + usize::from(offset.is_some()),
            MemoryPlacement::Committed | MemoryPlacement::Reserved | MemoryPlacement::Unbound => 0,
            MemoryPlacement::Backed { .. } => 2,
        };
        let mut state = serializer.serialize_struct("MemoryResource", fields)?;
        state.serialize_field("id", &self.id.raw())?;
        state.serialize_field("kind", &self.kind)?;
        state.serialize_field("name", &self.name)?;
        if let Some(bytes) = self.bytes {
            state.serialize_field("bytes", &bytes)?;
        }
        if let Some(format) = &self.format {
            state.serialize_field("format", format)?;
        }
        if let Some(extent) = &self.extent {
            state.serialize_field("extent", extent)?;
        }
        state.serialize_field("placement", self.placement.name())?;
        match &self.placement {
            MemoryPlacement::Allocated { heap, offset } => {
                state.serialize_field("heap", &heap.raw())?;
                if let Some(offset) = offset {
                    state.serialize_field("offset", offset)?;
                }
            }
            MemoryPlacement::Committed | MemoryPlacement::Reserved | MemoryPlacement::Unbound => {}
            MemoryPlacement::Backed { resource, offset } => {
                state.serialize_field("backing", &resource.raw())?;
                state.serialize_field("offset", offset)?;
            }
        }
        state.end()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MemoryAllocation {
    #[serde(serialize_with = "crate::serde_support::object_id")]
    pub id: ObjectId,
    pub kind: String,
    pub name: String,
    pub bytes: u64,
    #[serde(
        serialize_with = "crate::serde_support::map_pairs",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub fields: Vec<(String, String)>,
    pub placed: usize,
    pub assigned_bytes: u64,
    pub occupied_bytes: u64,
    pub aliased_bytes: u64,
    pub unlocated: usize,
    pub unlocated_bytes: u64,
}

impl MemoryAllocation {
    pub fn new(id: ObjectId, kind: impl Into<String>, name: impl Into<String>, bytes: u64) -> Self {
        Self {
            id,
            kind: kind.into(),
            name: name.into(),
            bytes,
            fields: Vec::new(),
            placed: 0,
            assigned_bytes: 0,
            occupied_bytes: 0,
            aliased_bytes: 0,
            unlocated: 0,
            unlocated_bytes: 0,
        }
    }

    pub fn with_fields(mut self, fields: Vec<(String, String)>) -> Self {
        self.fields = fields;
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct MemoryTotals {
    pub resources: usize,
    pub bytes: u64,
    pub unknown: usize,
    pub backed: usize,
    pub backed_bytes: u64,
    pub allocations: usize,
    pub allocated_bytes: u64,
    pub occupied_bytes: u64,
    pub aliased_bytes: u64,
    pub unlocated: usize,
    pub unlocated_bytes: u64,
}

impl MemoryTotals {
    fn write_fields(&self, out: &mut String) {
        let _ = write!(
            out,
            "resources={} bytes={}",
            self.resources,
            bytes(self.bytes)
        );
        if self.unknown > 0 {
            let _ = write!(out, " unknown={}", self.unknown);
        }
        if self.backed > 0 {
            let _ = write!(
                out,
                " backed={} backed_bytes={}",
                self.backed,
                bytes(self.backed_bytes)
            );
        }
        if self.allocations > 0 {
            let _ = write!(
                out,
                " allocations={} allocated={} occupied={} aliased={}",
                self.allocations,
                bytes(self.allocated_bytes),
                bytes(self.occupied_bytes),
                bytes(self.aliased_bytes),
            );
        }
        if self.unlocated > 0 {
            let _ = write!(
                out,
                " unlocated={} unlocated_bytes={}",
                self.unlocated,
                bytes(self.unlocated_bytes)
            );
        }
    }

    pub fn summary_line(&self) -> String {
        let mut out = String::from("memory ");
        self.write_fields(&mut out);
        out.push('\n');
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MemoryReport {
    pub frame: u32,
    pub totals: MemoryTotals,
    pub allocations: Vec<MemoryAllocation>,
    pub resources: Vec<MemoryResource>,
    #[serde(skip)]
    pub omitted_allocations: usize,
    #[serde(skip)]
    pub omitted_resources: usize,
}

fn union_bytes(mut spans: Vec<(u64, u64)>) -> u64 {
    spans.sort_unstable();
    let mut total = 0u64;
    let mut current: Option<(u64, u64)> = None;
    for (start, end) in spans {
        if start >= end {
            continue;
        }
        current = match current {
            None => Some((start, end)),
            Some((current_start, current_end)) if start <= current_end => {
                Some((current_start, current_end.max(end)))
            }
            Some((current_start, current_end)) => {
                total = total.saturating_add(current_end - current_start);
                Some((start, end))
            }
        };
    }
    if let Some((start, end)) = current {
        total = total.saturating_add(end - start);
    }
    total
}

impl MemoryReport {
    pub fn build(
        frame: u32,
        mut resources: Vec<MemoryResource>,
        mut allocations: Vec<MemoryAllocation>,
    ) -> Self {
        resources.sort_by_key(|resource| resource.id.raw());
        allocations.sort_by_key(|allocation| allocation.id.raw());
        let allocation_index: BTreeMap<ObjectId, usize> = allocations
            .iter()
            .enumerate()
            .map(|(index, allocation)| (allocation.id, index))
            .collect();
        let mut intervals = vec![Vec::new(); allocations.len()];
        let mut located_assigned = vec![0u64; allocations.len()];
        let mut totals = MemoryTotals {
            resources: resources.len(),
            ..Default::default()
        };
        for resource in &resources {
            let bytes = resource.bytes.unwrap_or(0);
            match &resource.placement {
                MemoryPlacement::Backed { .. } => {
                    totals.backed += 1;
                    totals.backed_bytes = totals.backed_bytes.saturating_add(bytes);
                }
                _ => {
                    totals.bytes = totals.bytes.saturating_add(bytes);
                }
            }
            if resource.bytes.is_none() {
                totals.unknown += 1;
            }
            let MemoryPlacement::Allocated { heap, offset } = &resource.placement else {
                continue;
            };
            let Some(index) = allocation_index.get(heap).copied() else {
                continue;
            };
            let allocation = &mut allocations[index];
            allocation.placed += 1;
            match (resource.bytes, offset) {
                (Some(size), Some(offset)) => {
                    allocation.assigned_bytes = allocation.assigned_bytes.saturating_add(size);
                    if let Some(end) = offset.checked_add(size) {
                        if size > 0 {
                            intervals[index].push((*offset, end));
                            located_assigned[index] = located_assigned[index].saturating_add(size);
                        }
                    } else {
                        allocation.unlocated += 1;
                        allocation.unlocated_bytes =
                            allocation.unlocated_bytes.saturating_add(size);
                    }
                }
                (Some(size), None) => {
                    allocation.assigned_bytes = allocation.assigned_bytes.saturating_add(size);
                    allocation.unlocated += 1;
                    allocation.unlocated_bytes = allocation.unlocated_bytes.saturating_add(size);
                }
                (None, _) => {
                    allocation.unlocated += 1;
                }
            }
        }
        for (index, allocation) in allocations.iter_mut().enumerate() {
            let occupied = union_bytes(std::mem::take(&mut intervals[index]));
            allocation.occupied_bytes = occupied;
            allocation.aliased_bytes = located_assigned[index].saturating_sub(occupied);
            totals.allocations += 1;
            totals.allocated_bytes = totals.allocated_bytes.saturating_add(allocation.bytes);
            totals.occupied_bytes = totals.occupied_bytes.saturating_add(occupied);
            totals.aliased_bytes = totals
                .aliased_bytes
                .saturating_add(allocation.aliased_bytes);
            totals.unlocated += allocation.unlocated;
            totals.unlocated_bytes = totals
                .unlocated_bytes
                .saturating_add(allocation.unlocated_bytes);
        }
        Self {
            frame,
            totals,
            allocations,
            resources,
            omitted_allocations: 0,
            omitted_resources: 0,
        }
    }

    pub fn limited(&self, limit: usize) -> Self {
        let mut result = self.clone();
        result.resources.sort_by(|left, right| {
            right
                .bytes
                .unwrap_or(0)
                .cmp(&left.bytes.unwrap_or(0))
                .then_with(|| left.id.raw().cmp(&right.id.raw()))
        });
        result.allocations.sort_by(|left, right| {
            right
                .bytes
                .cmp(&left.bytes)
                .then_with(|| left.id.raw().cmp(&right.id.raw()))
        });
        result.omitted_resources = result.resources.len().saturating_sub(limit);
        result.omitted_allocations = result.allocations.len().saturating_sub(limit);
        result.resources.truncate(limit);
        result.allocations.truncate(limit);
        result
    }

    pub fn omitted(&self) -> String {
        crate::listing::more(&[
            ("allocations", self.omitted_allocations),
            ("resources", self.omitted_resources),
        ])
    }

    pub fn text(&self) -> String {
        let mut out = format!("memory frame={} ", self.frame);
        self.totals.write_fields(&mut out);
        out.push('\n');
        for allocation in &self.allocations {
            let _ = write!(
                out,
                "allocation {} kind={} name={} bytes={}",
                allocation.id.raw(),
                allocation.kind,
                quote(&allocation.name),
                bytes(allocation.bytes)
            );
            for (key, value) in &allocation.fields {
                let _ = write!(out, " {key}={value}");
            }
            let _ = writeln!(
                out,
                " placed={} assigned={} occupied={} aliased={} unlocated={} unlocated_bytes={}",
                allocation.placed,
                bytes(allocation.assigned_bytes),
                bytes(allocation.occupied_bytes),
                bytes(allocation.aliased_bytes),
                allocation.unlocated,
                bytes(allocation.unlocated_bytes)
            );
        }
        for resource in &self.resources {
            let size = resource.bytes.map(bytes).unwrap_or_else(|| "-".to_owned());
            let _ = write!(
                out,
                "resource {} kind={} name={} bytes={}",
                resource.id.raw(),
                resource.kind,
                quote(&resource.name),
                size
            );
            if let Some(format) = &resource.format {
                let _ = write!(out, " format={format}");
            }
            if let Some(extent) = resource.extent {
                let _ = write!(out, " extent={}x{}x{}", extent[0], extent[1], extent[2]);
            }
            let _ = write!(out, " placement={}", resource.placement.name());
            match &resource.placement {
                MemoryPlacement::Allocated { heap, offset } => {
                    let _ = write!(out, " memory={}", heap.raw());
                    if let Some(offset) = offset {
                        let _ = write!(out, " offset={offset}");
                    }
                }
                MemoryPlacement::Backed { resource, offset } => {
                    let _ = write!(out, " backing={} offset={offset}", resource.raw());
                }
                MemoryPlacement::Committed
                | MemoryPlacement::Reserved
                | MemoryPlacement::Unbound => {}
            }
            out.push('\n');
        }
        out.push_str(&self.omitted());
        out
    }
}
