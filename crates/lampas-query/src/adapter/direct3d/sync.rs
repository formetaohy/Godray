use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_model::direct3d as md;

use crate::sync::{SyncDiagnostic, SyncOperation, SyncReport, flags_u32};

const LEGACY_STATES: &[(u32, &str)] = &[
    (0x1, "VERTEX_AND_CONSTANT_BUFFER"),
    (0x2, "INDEX_BUFFER"),
    (0x4, "RENDER_TARGET"),
    (0x8, "UNORDERED_ACCESS"),
    (0x10, "DEPTH_WRITE"),
    (0x20, "DEPTH_READ"),
    (0x40, "NON_PIXEL_SHADER_RESOURCE"),
    (0x80, "PIXEL_SHADER_RESOURCE"),
    (0x100, "STREAM_OUT"),
    (0x200, "INDIRECT_ARGUMENT"),
    (0x400, "COPY_DEST"),
    (0x800, "COPY_SOURCE"),
    (0x1000, "RESOLVE_DEST"),
    (0x2000, "RESOLVE_SOURCE"),
    (0x40_0000, "RAYTRACING_ACCELERATION_STRUCTURE"),
    (0x100_0000, "SHADING_RATE_SOURCE"),
    (0x1_0000, "VIDEO_DECODE_READ"),
    (0x2_0000, "VIDEO_DECODE_WRITE"),
    (0x4_0000, "VIDEO_PROCESS_READ"),
    (0x8_0000, "VIDEO_PROCESS_WRITE"),
    (0x20_0000, "VIDEO_ENCODE_READ"),
    (0x80_0000, "VIDEO_ENCODE_WRITE"),
];

const TRANSITION_FLAGS: &[(u32, &str)] =
    &[(1, "BEGIN_ONLY"), (2, "END_ONLY"), (0x1000, "ALIASING")];

const TEXTURE_BARRIER_FLAGS: &[(u32, &str)] = &[(1, "DISCARD"), (2, "ALIAS")];

const BARRIER_SYNCS: &[(u32, &str)] = &[
    (0x8000_0000, "SPLIT"),
    (0x800000, "BUILD_RAYTRACING_ACCELERATION_STRUCTURE"),
    (0x1000000, "COPY_RAYTRACING_ACCELERATION_STRUCTURE"),
    (0x400000, "VIDEO_ENCODE"),
    (0x200000, "VIDEO_PROCESS"),
    (0x100000, "VIDEO_DECODE"),
    (0x8000, "CLEAR_UNORDERED_ACCESS_VIEW"),
    (
        0x4000,
        "EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO",
    ),
    (0x2000, "NON_PIXEL_SHADING"),
    (0x1000, "ALL_SHADING"),
    (0x800, "EXECUTE_INDIRECT"),
    (0x400, "RESOLVE"),
    (0x200, "COPY"),
    (0x100, "RAYTRACING"),
    (0x80, "COMPUTE_SHADING"),
    (0x40, "RENDER_TARGET"),
    (0x20, "DEPTH_STENCIL"),
    (0x10, "PIXEL_SHADING"),
    (0x8, "VERTEX_SHADING"),
    (0x4, "INDEX_INPUT"),
    (0x2, "DRAW"),
    (0x1, "ALL"),
];

const BARRIER_ACCESSES: &[(u32, &str)] = &[
    (0x40_0000, "VIDEO_ENCODE_WRITE"),
    (0x20_0000, "VIDEO_ENCODE_READ"),
    (0x10_0000, "VIDEO_PROCESS_WRITE"),
    (0x8_0000, "VIDEO_PROCESS_READ"),
    (0x4_0000, "VIDEO_DECODE_WRITE"),
    (0x2_0000, "VIDEO_DECODE_READ"),
    (0x1_0000, "SHADING_RATE_SOURCE"),
    (0x8000, "RAYTRACING_ACCELERATION_STRUCTURE_WRITE"),
    (0x4000, "RAYTRACING_ACCELERATION_STRUCTURE_READ"),
    (0x2000, "RESOLVE_SOURCE"),
    (0x1000, "RESOLVE_DEST"),
    (0x800, "COPY_SOURCE"),
    (0x400, "COPY_DEST"),
    (0x200, "INDIRECT_ARGUMENT"),
    (0x100, "STREAM_OUTPUT"),
    (0x80, "SHADER_RESOURCE"),
    (0x40, "DEPTH_STENCIL_READ"),
    (0x20, "DEPTH_STENCIL_WRITE"),
    (0x10, "UNORDERED_ACCESS"),
    (0x8, "RENDER_TARGET"),
    (0x4, "INDEX_BUFFER"),
    (0x2, "CONSTANT_BUFFER"),
    (0x1, "VERTEX_BUFFER"),
];

const BARRIER_LAYOUTS: &[(u32, &str)] = &[
    (u32::MAX, "UNDEFINED"),
    (0, "COMMON"),
    (1, "GENERIC_READ"),
    (2, "RENDER_TARGET"),
    (3, "UNORDERED_ACCESS"),
    (4, "DEPTH_STENCIL_WRITE"),
    (5, "DEPTH_STENCIL_READ"),
    (6, "SHADER_RESOURCE"),
    (7, "COPY_SOURCE"),
    (8, "COPY_DEST"),
    (9, "RESOLVE_SOURCE"),
    (10, "RESOLVE_DEST"),
    (11, "SHADING_RATE_SOURCE"),
    (12, "VIDEO_DECODE_READ"),
    (13, "VIDEO_DECODE_WRITE"),
    (14, "VIDEO_PROCESS_READ"),
    (15, "VIDEO_PROCESS_WRITE"),
    (16, "VIDEO_ENCODE_READ"),
    (17, "VIDEO_ENCODE_WRITE"),
    (18, "DIRECT_QUEUE_COMMON"),
    (19, "DIRECT_QUEUE_GENERIC_READ"),
    (20, "DIRECT_QUEUE_UNORDERED_ACCESS"),
    (21, "DIRECT_QUEUE_SHADER_RESOURCE"),
    (22, "DIRECT_QUEUE_COPY_SOURCE"),
    (23, "DIRECT_QUEUE_COPY_DEST"),
    (24, "COMPUTE_QUEUE_COMMON"),
    (25, "COMPUTE_QUEUE_GENERIC_READ"),
    (26, "COMPUTE_QUEUE_UNORDERED_ACCESS"),
    (27, "COMPUTE_QUEUE_SHADER_RESOURCE"),
    (28, "COMPUTE_QUEUE_COPY_SOURCE"),
    (29, "COMPUTE_QUEUE_COPY_DEST"),
    (30, "VIDEO_QUEUE_COMMON"),
];

fn legacy_state_name(state: u32) -> String {
    if state == 0 {
        return "COMMON".to_owned();
    }
    if state == 2755 {
        return "GENERIC_READ".to_owned();
    }
    if state == 192 {
        return "ALL_SHADER_RESOURCE".to_owned();
    }
    flags_u32(state, LEGACY_STATES).unwrap_or_else(|| format!("{state:#x}"))
}

fn barrier_sync_name(value: u32) -> String {
    flags_u32(value, BARRIER_SYNCS).unwrap_or_else(|| "NONE".to_owned())
}

fn barrier_access_name(value: u32) -> String {
    if value == 0 {
        return "COMMON".to_owned();
    }
    if value == 0x8000_0000 {
        return "NO_ACCESS".to_owned();
    }
    flags_u32(value, BARRIER_ACCESSES).unwrap_or_else(|| format!("{value:#x}"))
}

fn barrier_layout_name(value: u32) -> String {
    BARRIER_LAYOUTS
        .iter()
        .find(|(candidate, _)| *candidate == value)
        .map_or_else(|| format!("{value:#x}"), |(_, name)| (*name).to_owned())
}

fn resource_fields(capture: &Capture, row: &mut SyncOperation, resource: ObjectId) {
    row.resource = Some(resource);
    if let Some(info) = capture.resources.get(&resource) {
        row.resource_kind = Some(info.resource.kind.kind_name().replace(' ', "-"));
        if !info.name.is_empty() {
            row.resource_name = Some(info.name.clone());
        }
    }
}

fn subresource_range(value: u32) -> String {
    if value == u32::MAX {
        "all".to_owned()
    } else {
        format!("subresource={value}")
    }
}

fn resource_metadata(capture: &Capture, resource: ObjectId) -> (Option<String>, Option<String>) {
    let Some(entry) = capture.resources.get(&resource) else {
        return (None, None);
    };
    (
        Some(entry.resource.kind.kind_name().replace(' ', "-")),
        (!entry.name.is_empty()).then(|| entry.name.clone()),
    )
}

fn subresource_indices(desc: &md::ResourceDesc, subresource: u32) -> Vec<usize> {
    let count = desc.subresource_count() as usize;
    if subresource == u32::MAX {
        return (0..count).collect();
    }
    let index = subresource as usize;
    (index < count).then_some(index).into_iter().collect()
}

fn texture_range_indices(
    desc: &md::ResourceDesc,
    range: md::BarrierSubresourceRange,
) -> Vec<usize> {
    let md::ResourceKind::Texture(texture) = &desc.kind else {
        return Vec::new();
    };
    let count = desc.subresource_count() as usize;
    let mips = u32::from(texture.mip_levels.max(1));
    let arrays = if texture.dimension == md::TextureDimension::Texture3D {
        1
    } else {
        u32::from(texture.depth_or_array_size.max(1))
    };
    let planes = desc.plane_count();
    let first_mip = range.index_or_first_mip.min(mips);
    let mip_count = if range.num_mip_levels == 0 {
        mips.saturating_sub(first_mip)
    } else {
        range.num_mip_levels.min(mips.saturating_sub(first_mip))
    };
    let first_array = range.first_array_slice.min(arrays);
    let array_count = if range.num_array_slices == 0 {
        arrays.saturating_sub(first_array)
    } else {
        range
            .num_array_slices
            .min(arrays.saturating_sub(first_array))
    };
    let first_plane = range.first_plane.min(planes);
    let plane_count = if range.num_planes == 0 {
        planes.saturating_sub(first_plane)
    } else {
        range.num_planes.min(planes.saturating_sub(first_plane))
    };
    let mut indices = Vec::new();
    for plane in first_plane..first_plane.saturating_add(plane_count) {
        for array in first_array..first_array.saturating_add(array_count) {
            for mip in first_mip..first_mip.saturating_add(mip_count) {
                let index = (mip + array * mips + plane * mips * arrays) as usize;
                if index < count {
                    indices.push(index);
                }
            }
        }
    }
    indices
}

struct StateTracker<'a> {
    capture: &'a Capture,
    frame_states: Option<&'a BTreeMap<ObjectId, Vec<u32>>>,
    frame_layouts: Option<&'a BTreeMap<ObjectId, Vec<Option<u32>>>>,
    legacy: BTreeMap<ObjectId, Vec<Option<u32>>>,
    layouts: BTreeMap<ObjectId, Vec<Option<u32>>>,
}

impl<'a> StateTracker<'a> {
    fn new(capture: &'a Capture, frame: Option<&'a lampas_direct3d::file::Frame>) -> Self {
        Self {
            capture,
            frame_states: frame.map(|entry| &entry.resource_states),
            frame_layouts: frame.map(|entry| &entry.resource_layouts),
            legacy: BTreeMap::new(),
            layouts: BTreeMap::new(),
        }
    }

    fn legacy_states(&mut self, resource: ObjectId) -> Option<&mut Vec<Option<u32>>> {
        if !self.legacy.contains_key(&resource) {
            let entry = self.capture.resources.get(&resource)?;
            let count = entry.resource.subresource_count() as usize;
            let initial = entry.resource.initial_state;
            let states = match self
                .frame_states
                .and_then(|states| states.get(&resource))
                .filter(|states| states.len() == count)
            {
                Some(states) => states.iter().copied().map(Some).collect(),
                None => vec![Some(initial); count],
            };
            self.legacy.insert(resource, states);
        }
        self.legacy.get_mut(&resource)
    }

    fn layout_states(&mut self, resource: ObjectId) -> Option<&mut Vec<Option<u32>>> {
        if !self.layouts.contains_key(&resource) {
            let entry = self.capture.resources.get(&resource)?;
            let count = entry.resource.subresource_count() as usize;
            let initial = entry.resource.initial_layout;
            let layouts = match self
                .frame_layouts
                .and_then(|layouts| layouts.get(&resource))
                .filter(|layouts| layouts.len() == count)
            {
                Some(layouts) => layouts.clone(),
                None => vec![initial; count],
            };
            self.layouts.insert(resource, layouts);
        }
        self.layouts.get_mut(&resource)
    }

    fn diagnose_legacy(
        &mut self,
        report: &mut SyncReport,
        event: u32,
        resource: ObjectId,
        subresource: u32,
        before: u32,
        after: u32,
        flags: u32,
    ) {
        let Some(indices) = self
            .capture
            .resources
            .get(&resource)
            .map(|entry| subresource_indices(&entry.resource, subresource))
        else {
            return;
        };
        let Some(states) = self.legacy_states(resource) else {
            return;
        };
        if flags & 3 != 0 {
            for index in indices {
                if let Some(slot) = states.get_mut(index) {
                    *slot = None;
                }
            }
            return;
        }
        let mut expected = Vec::new();
        for index in indices {
            let Some(slot) = states.get_mut(index) else {
                continue;
            };
            if let Some(tracked) = *slot {
                let name = legacy_state_name(tracked);
                if tracked != before && !expected.contains(&name) {
                    expected.push(name);
                }
            }
            *slot = Some(after);
        }
        if expected.is_empty() {
            return;
        }
        let expected = expected.join(",");
        let declared = legacy_state_name(before);
        let (kind, name) = resource_metadata(self.capture, resource);
        report.diagnostics.push(
            SyncDiagnostic::new(
                event,
                "state-mismatch",
                Some(resource),
                Some(expected.clone()),
                Some(declared.clone()),
                format!(
                    "barrier before state {declared} differs from tracked {expected} for {}",
                    subresource_range(subresource)
                ),
            )
            .with_resource(kind, name),
        );
    }

    fn diagnose_enhanced_texture(
        &mut self,
        report: &mut SyncReport,
        event: u32,
        resource: ObjectId,
        range: md::BarrierSubresourceRange,
        layout_before: u32,
        layout_after: u32,
        flags: u32,
    ) {
        let Some(desc) = self
            .capture
            .resources
            .get(&resource)
            .map(|entry| entry.resource.clone())
        else {
            return;
        };
        let indices = texture_range_indices(&desc, range);
        let Some(layouts) = self.layout_states(resource) else {
            return;
        };
        let mut expected = Vec::new();
        for index in indices {
            let Some(slot) = layouts.get_mut(index) else {
                continue;
            };
            if let Some(tracked) = *slot
                && flags & 1 == 0
            {
                let name = barrier_layout_name(tracked);
                if tracked != layout_before && !expected.contains(&name) {
                    expected.push(name);
                }
            }
            *slot = Some(layout_after);
        }
        if expected.is_empty() {
            return;
        }
        let expected = expected.join(",");
        let declared = barrier_layout_name(layout_before);
        let (kind, name) = resource_metadata(self.capture, resource);
        report.diagnostics.push(
            SyncDiagnostic::new(
                event,
                "layout-mismatch",
                Some(resource),
                Some(expected.clone()),
                Some(declared.clone()),
                format!("enhanced barrier layout {declared} differs from tracked {expected}"),
            )
            .with_resource(kind, name),
        );
    }
}

fn push_barrier(
    capture: &Capture,
    tracker: &mut StateTracker<'_>,
    report: &mut SyncReport,
    event: u32,
    command: &str,
    barrier: &md::ResourceBarrier,
) {
    match barrier {
        md::ResourceBarrier::Transition {
            resource,
            subresource,
            before,
            after,
            flags,
        } => {
            let mut row = SyncOperation::new(event, "transition", command.to_owned());
            resource_fields(capture, &mut row, *resource);
            row.range = Some(subresource_range(*subresource));
            row.before = Some(legacy_state_name(*before));
            row.after = Some(legacy_state_name(*after));
            row.flags = flags_u32(*flags, TRANSITION_FLAGS);
            report.operations.push(row);
            tracker.diagnose_legacy(
                report,
                event,
                *resource,
                *subresource,
                *before,
                *after,
                *flags,
            );
        }
        md::ResourceBarrier::Uav { resource } => {
            let mut row = SyncOperation::new(event, "uav-barrier", command.to_owned());
            if let Some(resource) = resource {
                resource_fields(capture, &mut row, *resource);
            } else {
                row.range = Some("global".to_owned());
            }
            report.operations.push(row);
        }
        md::ResourceBarrier::Aliasing { before, after } => {
            let mut row = SyncOperation::new(event, "aliasing-barrier", command.to_owned());
            if let Some(resource) = before.or(*after) {
                resource_fields(capture, &mut row, resource);
            }
            row.detail = Some(format!(
                "before={} after={}",
                before.map_or_else(|| "global".to_owned(), |id| id.raw().to_string()),
                after.map_or_else(|| "global".to_owned(), |id| id.raw().to_string())
            ));
            report.operations.push(row);
        }
    }
}

fn push_enhanced(
    capture: &Capture,
    tracker: &mut StateTracker<'_>,
    report: &mut SyncReport,
    event: u32,
    command: &str,
    barrier: &md::EnhancedBarrier,
    detail: Option<String>,
) {
    match barrier {
        md::EnhancedBarrier::Global {
            sync_before,
            sync_after,
            access_before,
            access_after,
        } => {
            let mut row = SyncOperation::new(event, "global-barrier", command.to_owned());
            row.source_stage = Some(barrier_sync_name(*sync_before));
            row.source_access = Some(barrier_access_name(*access_before));
            row.destination_stage = Some(barrier_sync_name(*sync_after));
            row.destination_access = Some(barrier_access_name(*access_after));
            row.detail = detail;
            report.operations.push(row);
        }
        md::EnhancedBarrier::Texture {
            resource,
            range,
            sync_before,
            sync_after,
            access_before,
            access_after,
            layout_before,
            layout_after,
            flags,
        } => {
            let mut row = SyncOperation::new(event, "enhanced-texture", command.to_owned());
            resource_fields(capture, &mut row, *resource);
            row.range = Some(format!(
                "mip={}+{} layer={}+{} plane={}+{}",
                range.index_or_first_mip,
                range.num_mip_levels,
                range.first_array_slice,
                range.num_array_slices,
                range.first_plane,
                range.num_planes
            ));
            row.before = Some(barrier_layout_name(*layout_before));
            row.after = Some(barrier_layout_name(*layout_after));
            row.source_stage = Some(barrier_sync_name(*sync_before));
            row.source_access = Some(barrier_access_name(*access_before));
            row.destination_stage = Some(barrier_sync_name(*sync_after));
            row.destination_access = Some(barrier_access_name(*access_after));
            row.flags = flags_u32(*flags, TEXTURE_BARRIER_FLAGS);
            row.detail = detail;
            report.operations.push(row);
            tracker.diagnose_enhanced_texture(
                report,
                event,
                *resource,
                *range,
                *layout_before,
                *layout_after,
                *flags,
            );
        }
        md::EnhancedBarrier::Buffer {
            resource,
            offset,
            size,
            sync_before,
            sync_after,
            access_before,
            access_after,
        } => {
            let mut row = SyncOperation::new(event, "enhanced-buffer", command.to_owned());
            resource_fields(capture, &mut row, *resource);
            row.range = Some(format!("offset={offset}+{size}"));
            row.source_stage = Some(barrier_sync_name(*sync_before));
            row.source_access = Some(barrier_access_name(*access_before));
            row.destination_stage = Some(barrier_sync_name(*sync_after));
            row.destination_access = Some(barrier_access_name(*access_after));
            row.detail = detail;
            report.operations.push(row);
        }
        md::EnhancedBarrier::DescriptorHeap {
            descriptor,
            num_descriptors,
            sync_before,
            sync_after,
            access_before,
            access_after,
        } => {
            let mut row = SyncOperation::new(event, "enhanced-descriptor-heap", command.to_owned());
            resource_fields(capture, &mut row, descriptor.heap);
            row.range = Some(format!(
                "descriptor={}+{}",
                descriptor.index, num_descriptors
            ));
            row.source_stage = Some(barrier_sync_name(*sync_before));
            row.source_access = Some(barrier_access_name(*access_before));
            row.destination_stage = Some(barrier_sync_name(*sync_after));
            row.destination_access = Some(barrier_access_name(*access_after));
            row.detail = detail;
            report.operations.push(row);
        }
    }
}

pub fn sync_report(capture: &Capture, frame: u32) -> SyncReport {
    let mut report = SyncReport::new(frame);
    let Some(entry) = capture.frames.get(&frame) else {
        return report;
    };
    let mut tracker = StateTracker::new(capture, Some(entry));
    for (index, command) in entry.commands().enumerate() {
        let event = index as u32 + 1;
        let label = super::command_description(command);
        match command {
            md::Command::Barrier(barrier) => {
                push_barrier(capture, &mut tracker, &mut report, event, &label, barrier);
            }
            md::Command::EnhancedBarriers { barriers } => {
                for barrier in barriers {
                    push_enhanced(
                        capture,
                        &mut tracker,
                        &mut report,
                        event,
                        &label,
                        barrier,
                        None,
                    );
                }
            }
            md::Command::FenceWaitBarrier { barriers, fences } => {
                for barrier in barriers {
                    push_enhanced(
                        capture,
                        &mut tracker,
                        &mut report,
                        event,
                        &label,
                        barrier,
                        None,
                    );
                }
                let list = fences
                    .iter()
                    .map(|fence| format!("{}@{}", fence.fence.raw(), fence.value))
                    .collect::<Vec<_>>()
                    .join(",");
                let mut row = SyncOperation::new(event, "fence-wait", label.clone());
                row.detail = Some(format!("fences={list}"));
                report.operations.push(row);
            }
            md::Command::FenceSignalBarrier {
                barriers,
                fence,
                value,
            } => {
                for barrier in barriers {
                    push_enhanced(
                        capture,
                        &mut tracker,
                        &mut report,
                        event,
                        &label,
                        barrier,
                        Some(format!("fence-signal {}@{}", fence.raw(), value)),
                    );
                }
                let mut row = SyncOperation::new(event, "fence-signal", label.clone());
                row.detail = Some(format!("fence={} value={value}", fence.raw()));
                report.operations.push(row);
            }
            _ => {}
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_legacy_states_and_enhanced_masks() {
        assert_eq!(legacy_state_name(0), "COMMON");
        assert_eq!(legacy_state_name(0x4), "RENDER_TARGET");
        assert_eq!(legacy_state_name(0x40 | 0x80), "ALL_SHADER_RESOURCE");
        assert_eq!(
            legacy_state_name(0x100 | 0x200),
            "STREAM_OUT|INDIRECT_ARGUMENT"
        );
        assert_eq!(legacy_state_name(2755), "GENERIC_READ");
        assert_eq!(barrier_access_name(0), "COMMON");
        assert_eq!(barrier_access_name(0x8000_0000), "NO_ACCESS");
        assert_eq!(
            barrier_access_name(0x80 | 0x10),
            "SHADER_RESOURCE|UNORDERED_ACCESS"
        );
        assert_eq!(barrier_layout_name(u32::MAX), "UNDEFINED");
        assert_eq!(barrier_layout_name(4), "DEPTH_STENCIL_WRITE");
    }
}
