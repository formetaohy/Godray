use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::{
    CaptureReader, CaptureStats, ChunkSpool, Section, SectionKind, SpoolTarget, Verification,
};
use lampas_model::ContentStage;
use lampas_model::direct3d::{BufferResource, CaptureInfo, DeviceInfo, Record, Submission};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("capture: {0}")]
    Capture(#[from] lampas_format::Error),
    #[error("model: {0}")]
    Model(#[from] lampas_model::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("capture names graphics API {0}, expected Direct3D 12")]
    WrongApi(GraphicsApi),
    #[error("direct3d capture frame {frame} is missing")]
    MissingFrame { frame: u32 },
    #[error("direct3d capture resource {resource} is missing")]
    MissingResource { resource: u32 },
    #[error("direct3d capture duplicates frame {frame}")]
    DuplicateFrame { frame: u32 },
    #[error("direct3d capture duplicates resource {resource}")]
    DuplicateResource { resource: u32 },
    #[error("direct3d capture frame {frame} is missing its {part}")]
    IncompleteFrame { frame: u32, part: &'static str },
    #[error("direct3d capture carries blocker: {0}")]
    Blocker(String),
    #[error("direct3d windows: {0}")]
    Windows(String),
}

#[derive(Clone, Debug)]
pub struct Resource {
    pub id: ObjectId,
    pub name: String,
    pub buffer: BufferResource,
    pub created: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub submission: Option<Submission>,
    pub begun: bool,
    pub ended: bool,
}

#[derive(Clone, Debug)]
pub struct Capture {
    pub info: Option<CaptureInfo>,
    pub device: Option<DeviceInfo>,
    pub resources: BTreeMap<ObjectId, Resource>,
    pub frames: BTreeMap<u32, Frame>,
    pub contents: BTreeMap<(u32, ObjectId, ContentStage), Vec<u8>>,
    pub blockers: Vec<String>,
    pub warnings: Vec<String>,
    pub stats: CaptureStats,
    pub file_bytes: u64,
    pub stored_bytes: u64,
    pub chunks: u64,
    pub path: PathBuf,
}

impl Capture {
    pub fn load(path: &Path, verification: Verification) -> Result<Self, Error> {
        let mut reader = CaptureReader::open(path, verification)?;
        let api = reader.api();
        if api != GraphicsApi::Direct3D12 {
            return Err(Error::WrongApi(api));
        }
        let mut capture = Self {
            info: None,
            device: None,
            resources: BTreeMap::new(),
            frames: BTreeMap::new(),
            contents: BTreeMap::new(),
            blockers: Vec::new(),
            warnings: Vec::new(),
            stats: CaptureStats {
                api,
                chunks: 0,
                stream: lampas_format::StreamStats::default(),
            },
            file_bytes: 0,
            stored_bytes: 0,
            chunks: 0,
            path: path.to_owned(),
        };
        let mut current_frame: u32 = 0;
        while let Some(chunk) = reader.next_metadata_chunk()? {
            let record = Record::decode(chunk.id, &chunk.data)?;
            match record {
                Record::CaptureInfo(info) => capture.info = Some(info),
                Record::Device(info) => capture.device = Some(info),
                Record::Resource { id, name, buffer } => {
                    if capture
                        .resources
                        .insert(
                            id,
                            Resource {
                                id,
                                name,
                                buffer,
                                created: current_frame.max(1),
                            },
                        )
                        .is_some()
                    {
                        return Err(Error::DuplicateResource { resource: id.raw() });
                    }
                }
                Record::Submission { frame, submission } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.submission.is_some() {
                        return Err(Error::DuplicateFrame { frame });
                    }
                    entry.submission = Some(submission);
                }
                Record::FrameBegin(frame) => {
                    if frame == 0 {
                        return Err(Error::DuplicateFrame { frame });
                    }
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.begun {
                        return Err(Error::DuplicateFrame { frame });
                    }
                    entry.begun = true;
                    current_frame = current_frame.max(frame);
                }
                Record::FrameEnd(frame) => {
                    capture.frames.entry(frame).or_default().ended = true;
                }
                Record::Content {
                    frame,
                    stage,
                    resource,
                    data,
                } => {
                    capture.contents.insert((frame, resource, stage), data);
                }
                Record::Blocker(reason) => capture.blockers.push(reason),
                Record::Warning(reason) => capture.warnings.push(reason),
            }
        }
        let stats = reader.stats();
        capture.stats = stats;
        capture.file_bytes = reader.file_len();
        capture.stored_bytes = stats.stream.stored_bytes;
        capture.chunks = stats.chunks;
        for (&frame, entry) in &capture.frames {
            if !entry.begun {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "begin marker",
                });
            }
            if !entry.ended {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "end marker",
                });
            }
            if entry.submission.is_none() {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "submission",
                });
            }
        }
        Ok(capture)
    }

    pub fn frame_indices(&self) -> Vec<u32> {
        self.frames.keys().copied().collect()
    }

    pub fn select_frame(&self, requested: Option<u32>) -> Result<u32, Error> {
        match requested {
            Some(frame) => {
                if self.frames.contains_key(&frame) {
                    Ok(frame)
                } else {
                    Err(Error::MissingFrame { frame })
                }
            }
            None => self
                .frames
                .keys()
                .next_back()
                .copied()
                .ok_or(Error::MissingFrame { frame: 0 }),
        }
    }

    pub fn content(&self, frame: u32, resource: ObjectId, stage: ContentStage) -> Option<&[u8]> {
        self.contents
            .get(&(frame, resource, stage))
            .map(Vec::as_slice)
    }

    pub fn resource(&self, resource: ObjectId) -> Result<&Resource, Error> {
        self.resources.get(&resource).ok_or(Error::MissingResource {
            resource: resource.raw(),
        })
    }

    pub fn check_replayable(&self, frame: u32) -> Result<&Submission, Error> {
        if let Some(blocker) = self.blockers.first() {
            return Err(Error::Blocker(blocker.clone()));
        }
        self.frames
            .get(&frame)
            .and_then(|entry| entry.submission.as_ref())
            .ok_or(Error::MissingFrame { frame })
    }
}

pub fn write(path: &Path, records: &[Record]) -> Result<lampas_format::Written, Error> {
    let target = SpoolTarget::temporary();
    let mut objects = ChunkSpool::new(&target);
    let mut contents = ChunkSpool::new(&target);
    let mut recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    for record in records {
        let payload = record.encode()?;
        let spool = match record {
            Record::Content { .. } => &mut contents,
            Record::Submission { .. } => &mut recordings,
            Record::FrameBegin(_) | Record::FrameEnd(_) => &mut frames,
            _ => &mut objects,
        };
        spool.push(record.chunk_id(), record.category(), &payload)?;
    }
    let sections = [
        Section {
            kind: SectionKind::Objects,
            spool: &objects,
        },
        Section {
            kind: SectionKind::Contents,
            spool: &contents,
        },
        Section {
            kind: SectionKind::Recordings,
            spool: &recordings,
        },
        Section {
            kind: SectionKind::Frames,
            spool: &frames,
        },
    ];
    Ok(lampas_format::write(
        path,
        GraphicsApi::Direct3D12,
        &sections,
    )?)
}

pub fn summary(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "capture {}\n", capture.path.display());
    let _ = writeln!(out, "graphics {}\n", GraphicsApi::Direct3D12);
    if let Some(info) = &capture.info {
        let _ = writeln!(out, "executable {}\n", info.executable);
        let _ = writeln!(out, "featureLevel 0x{:x}\n", info.feature_level);
    }
    if let Some(device) = &capture.device {
        let _ = writeln!(out, "device {}\n", device.name);
        let _ = writeln!(out, "adapterLuid 0x{:016x}\n", device.adapter_luid);
    }
    let _ = writeln!(out, "resources {}\n", capture.resources.len());
    let _ = writeln!(out, "frames {}\n", capture.frames.len());
    for (&frame, entry) in &capture.frames {
        let count = entry
            .submission
            .as_ref()
            .map_or(0, |submission| submission.commands.len());
        let _ = writeln!(out, "frame {frame} commands {count}\n");
    }
    let content_bytes: u64 = capture
        .contents
        .values()
        .map(|data| data.len() as u64)
        .sum();
    let _ = writeln!(out, "contentBytes {}\n", content_bytes);
    for warning in &capture.warnings {
        let _ = writeln!(out, "warning {warning}\n");
    }
    for blocker in &capture.blockers {
        let _ = writeln!(out, "blocker {blocker}\n");
    }
    out
}

pub fn validate_text(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "valid {}\n", capture.path.display());
    let _ = writeln!(out, "api {}\n", GraphicsApi::Direct3D12);
    let _ = writeln!(out, "chunks {}\n", capture.chunks);
    let _ = writeln!(
        out,
        "raw {} stored {}\n",
        capture.stats.stream.raw_bytes, capture.stored_bytes
    );
    let _ = writeln!(out, "resources {}\n", capture.resources.len());
    let _ = writeln!(out, "frames {}\n", capture.frames.len());
    if !capture.blockers.is_empty() {
        let _ = writeln!(out, "blockers {}\n", capture.blockers.len());
        for blocker in &capture.blockers {
            let _ = writeln!(out, "blocker {blocker}\n");
        }
    }
    if !capture.warnings.is_empty() {
        let _ = writeln!(out, "warnings {}\n", capture.warnings.len());
        for warning in &capture.warnings {
            let _ = writeln!(out, "warning {warning}\n");
        }
    }
    out
}

pub fn frame_resources(capture: &Capture, frame: u32) -> Vec<ObjectId> {
    let mut ids = BTreeSet::new();
    for &(candidate, resource, stage) in capture.contents.keys() {
        if candidate == frame && stage == ContentStage::End {
            ids.insert(resource);
        }
    }
    ids.into_iter().collect()
}
