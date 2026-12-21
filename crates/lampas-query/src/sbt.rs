use std::collections::BTreeMap;
use std::fmt::Write as _;

use lampas_core::ObjectId;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Region {
    RayGeneration,
    Miss,
    HitGroup,
    Callable,
}

impl Region {
    pub const fn name(self) -> &'static str {
        match self {
            Self::RayGeneration => "ray-generation",
            Self::Miss => "miss",
            Self::HitGroup => "hit-group",
            Self::Callable => "callable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Group {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shaders: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum RecordStatus {
    Matched { group: Group },
    Unmatched { handle: String },
    MissingContent,
    Truncated,
    InvalidStride,
}

impl RecordStatus {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Matched { .. } => "matched",
            Self::Unmatched { .. } => "unmatched",
            Self::MissingContent => "missing-content",
            Self::Truncated => "truncated",
            Self::InvalidStride => "invalid-stride",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Record {
    pub index: u32,
    pub offset: u64,
    pub local_bytes: u64,
    #[serde(flatten)]
    pub status: RecordStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RegionReport {
    pub kind: Region,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buffer: Option<u32>,
    pub offset: u64,
    pub size: u64,
    pub stride: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handle_size: Option<u32>,
    pub records: u64,
    pub matched: u64,
    pub unmatched: u64,
    pub invalid: u64,
    pub shown: Vec<Record>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Dispatch {
    pub event: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<u32>,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<[u32; 3]>,
    pub regions: Vec<RegionReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub frame: u32,
    pub dispatches: Vec<Dispatch>,
}

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn build_group_map(
    groups: impl IntoIterator<Item = (u32, Vec<u8>, Group)>,
    handle_size: &mut Option<u32>,
    issues: &mut Vec<String>,
) -> BTreeMap<Vec<u8>, Group> {
    let mut map = BTreeMap::new();
    for (index, handle, group) in groups {
        if let Some(size) = handle_size
            && u32::try_from(handle.len()).ok() != Some(*size)
        {
            issues.push(format!(
                "shader group {index} handle has {} byte(s), expected {size}",
                handle.len()
            ));
            continue;
        }
        if handle.is_empty() {
            issues.push(format!("shader group {index} has an empty handle"));
            continue;
        }
        if handle_size.is_none() {
            *handle_size = u32::try_from(handle.len()).ok();
        }
        map.entry(handle).or_insert(group);
    }
    map
}

pub fn build_region(
    kind: Region,
    buffer: Option<ObjectId>,
    offset: u64,
    size: u64,
    stride: u64,
    handle_size: Option<u32>,
    content: Option<&[u8]>,
    handles: &BTreeMap<Vec<u8>, Group>,
    limit: usize,
) -> RegionReport {
    let mut issues = Vec::new();
    let buffer_id = buffer.filter(|buffer| !buffer.is_none());
    let loaded = content.filter(|_| buffer_id.is_some());
    if buffer_id.is_none() || size == 0 {
        return RegionReport {
            kind,
            buffer: buffer_id.map(|buffer| buffer.raw()),
            offset,
            size,
            stride,
            handle_size,
            records: 0,
            matched: 0,
            unmatched: 0,
            invalid: 0,
            shown: Vec::new(),
            issues,
        };
    }
    if loaded.is_none() {
        issues.push(format!(
            "buffer {} has no captured content",
            buffer_id.expect("buffer was checked").raw()
        ));
    }
    let Some(handle_size) = handle_size else {
        issues.push("shader group handle size is unavailable".to_owned());
        return RegionReport {
            kind,
            buffer: buffer_id.map(|buffer| buffer.raw()),
            offset,
            size,
            stride,
            handle_size: None,
            records: 0,
            matched: 0,
            unmatched: 0,
            invalid: 0,
            shown: Vec::new(),
            issues,
        };
    };
    let handle_bytes = u64::from(handle_size);
    let effective_stride = if stride == 0 { size } else { stride };
    let records = size.checked_div(effective_stride).unwrap_or(0);
    if effective_stride != 0 && !size.is_multiple_of(effective_stride) {
        issues.push(format!(
            "region size {size} is not a multiple of stride {effective_stride}"
        ));
    }
    let mut report = RegionReport {
        kind,
        buffer: buffer_id.map(|buffer| buffer.raw()),
        offset,
        size,
        stride,
        handle_size: Some(handle_size),
        records,
        matched: 0,
        unmatched: 0,
        invalid: 0,
        shown: Vec::new(),
        issues,
    };
    if effective_stride < handle_bytes {
        report.issues.push(format!(
            "stride {effective_stride} is smaller than handle size {handle_size}"
        ));
        report.invalid = records;
        for index in 0..records.min(u64::try_from(limit).unwrap_or(u64::MAX)) {
            let Some(record_offset) = index
                .checked_mul(effective_stride)
                .and_then(|delta| offset.checked_add(delta))
            else {
                report.invalid = report.invalid.saturating_sub(1);
                continue;
            };
            report.shown.push(Record {
                index: u32::try_from(index).unwrap_or(u32::MAX),
                offset: record_offset,
                local_bytes: 0,
                status: RecordStatus::InvalidStride,
            });
        }
        return report;
    }
    let local_bytes = effective_stride - handle_bytes;
    for index in 0..records {
        let Some(record_offset) = index
            .checked_mul(effective_stride)
            .and_then(|delta| offset.checked_add(delta))
        else {
            report.invalid += 1;
            break;
        };
        let status = match loaded {
            None => {
                report.invalid += 1;
                RecordStatus::MissingContent
            }
            Some(content) => {
                let start = usize::try_from(record_offset).ok();
                let end = start.and_then(|start| {
                    start
                        .checked_add(usize::try_from(handle_bytes).ok()?)
                        .filter(|end| *end <= content.len())
                });
                match (start, end) {
                    (Some(start), Some(end)) => {
                        let handle = &content[start..end];
                        match handles.get(handle) {
                            Some(group) => {
                                report.matched += 1;
                                RecordStatus::Matched {
                                    group: group.clone(),
                                }
                            }
                            None => {
                                report.unmatched += 1;
                                RecordStatus::Unmatched {
                                    handle: hex(handle),
                                }
                            }
                        }
                    }
                    _ => {
                        report.invalid += 1;
                        RecordStatus::Truncated
                    }
                }
            }
        };
        if index < u64::try_from(limit).unwrap_or(u64::MAX) {
            report.shown.push(Record {
                index: u32::try_from(index).unwrap_or(u32::MAX),
                offset: record_offset,
                local_bytes,
                status,
            });
        }
    }
    report
}

pub fn text(report: &Report) -> String {
    let mut out = format!(
        "sbt frame={} dispatches={}\n",
        report.frame,
        report.dispatches.len()
    );
    for dispatch in &report.dispatches {
        let pipeline = dispatch
            .pipeline
            .map_or_else(|| "-".to_owned(), |pipeline| pipeline.to_string());
        let size = dispatch
            .dimensions
            .map_or_else(|| "indirect".to_owned(), |[x, y, z]| format!("{x}x{y}x{z}"));
        let _ = writeln!(
            out,
            "dispatch event={} pipeline={pipeline} kind={} size={size} regions={}",
            dispatch.event,
            dispatch.kind,
            dispatch.regions.len()
        );
        for issue in &dispatch.issues {
            let _ = writeln!(
                out,
                "dispatch-issue event={} message={}",
                dispatch.event,
                crate::adapter::format::quote(issue)
            );
        }
        for region in &dispatch.regions {
            let buffer = region
                .buffer
                .map_or_else(|| "-".to_owned(), |buffer| buffer.to_string());
            let handle_size = region
                .handle_size
                .map_or_else(|| "-".to_owned(), |size| size.to_string());
            let _ = writeln!(
                out,
                "region event={} region={} buffer={buffer} offset={} size={} stride={} handleSize={handle_size} records={} matched={} unmatched={} invalid={} shown={}",
                dispatch.event,
                region.kind.name(),
                region.offset,
                region.size,
                region.stride,
                region.records,
                region.matched,
                region.unmatched,
                region.invalid,
                region.shown.len()
            );
            for issue in &region.issues {
                let _ = writeln!(
                    out,
                    "region-issue event={} region={} message={}",
                    dispatch.event,
                    region.kind.name(),
                    crate::adapter::format::quote(issue)
                );
            }
            for record in &region.shown {
                let _ = write!(
                    out,
                    "record event={} region={} index={} offset={} localBytes={} status={}",
                    dispatch.event,
                    region.kind.name(),
                    record.index,
                    record.offset,
                    record.local_bytes,
                    record.status.name()
                );
                match &record.status {
                    RecordStatus::Matched { group } => {
                        if let Some(index) = group.index {
                            let _ = write!(out, " group={index}");
                        }
                        if !group.name.is_empty() {
                            let _ =
                                write!(out, " name={}", crate::adapter::format::quote(&group.name));
                        }
                        let _ = write!(out, " kind={}", crate::adapter::format::quote(&group.kind));
                        if !group.shaders.is_empty() {
                            let _ = write!(out, " shaders={}", group.shaders.join(","));
                        }
                    }
                    RecordStatus::Unmatched { handle } => {
                        let _ = write!(out, " handle={handle}");
                    }
                    RecordStatus::MissingContent
                    | RecordStatus::Truncated
                    | RecordStatus::InvalidStride => {}
                }
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(index: u32, name: &str) -> Group {
        Group {
            index: Some(index),
            name: name.to_owned(),
            kind: "general".to_owned(),
            shaders: vec!["shader:7".to_owned()],
        }
    }

    #[test]
    fn regions_match_handles_and_report_local_data() {
        let mut handle_size = None;
        let mut issues = Vec::new();
        let handles = build_group_map(
            [
                (0, vec![1u8; 4], group(0, "raygen")),
                (1, vec![2u8; 4], group(1, "miss")),
            ],
            &mut handle_size,
            &mut issues,
        );
        assert_eq!(handle_size, Some(4));
        assert!(issues.is_empty());
        let content = [
            1, 1, 1, 1, 0xaa, 0xbb, 0xcc, 0xdd, 3, 3, 3, 3, 0, 0, 0, 0, 2, 2, 2, 2, 1, 2, 3, 4,
        ];
        let region = build_region(
            Region::Miss,
            Some(ObjectId::from_raw(9)),
            0,
            content.len() as u64,
            8,
            handle_size,
            Some(&content),
            &handles,
            2,
        );
        assert_eq!(region.records, 3);
        assert_eq!(region.matched, 2);
        assert_eq!(region.unmatched, 1);
        assert_eq!(region.invalid, 0);
        assert_eq!(region.shown.len(), 2);
        assert_eq!(region.shown[0].local_bytes, 4);
        assert!(matches!(
            &region.shown[0].status,
            RecordStatus::Matched { group } if group.name == "raygen"
        ));
        assert_eq!(
            region.shown[1].status,
            RecordStatus::Unmatched {
                handle: "03030303".to_owned()
            }
        );
    }

    #[test]
    fn missing_content_and_invalid_stride_are_explicit() {
        let handles = BTreeMap::new();
        let region = build_region(
            Region::RayGeneration,
            Some(ObjectId::from_raw(4)),
            0,
            16,
            8,
            Some(4),
            None,
            &handles,
            8,
        );
        assert_eq!(region.records, 2);
        assert_eq!(region.invalid, 2);
        assert_eq!(region.shown.len(), 2);
        assert_eq!(region.shown[0].status, RecordStatus::MissingContent);
        let region = build_region(
            Region::HitGroup,
            Some(ObjectId::from_raw(4)),
            0,
            16,
            2,
            Some(4),
            Some(&[0u8; 16]),
            &handles,
            8,
        );
        assert_eq!(region.invalid, 8);
        assert!(matches!(
            region.shown[0].status,
            RecordStatus::InvalidStride
        ));
    }

    #[test]
    fn report_text_lists_matches_and_issues() {
        let report = Report {
            frame: 1,
            dispatches: vec![Dispatch {
                event: 4,
                pipeline: Some(2),
                kind: "trace-rays",
                dimensions: Some([8, 4, 1]),
                regions: vec![RegionReport {
                    kind: Region::RayGeneration,
                    buffer: Some(5),
                    offset: 16,
                    size: 8,
                    stride: 8,
                    handle_size: Some(4),
                    records: 1,
                    matched: 1,
                    unmatched: 0,
                    invalid: 0,
                    shown: vec![Record {
                        index: 0,
                        offset: 16,
                        local_bytes: 4,
                        status: RecordStatus::Matched {
                            group: group(0, "main"),
                        },
                    }],
                    issues: Vec::new(),
                }],
                issues: vec!["indirect size was captured".to_owned()],
            }],
        };
        let out = text(&report);
        assert!(out.contains("dispatch event=4 pipeline=2 kind=trace-rays size=8x4x1"));
        assert!(out.contains("record event=4 region=ray-generation index=0 offset=16 localBytes=4 status=matched group=0 name=main kind=general shaders=shader:7"));
        assert!(out.contains("dispatch-issue event=4"));
    }
}
