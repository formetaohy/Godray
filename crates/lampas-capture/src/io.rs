use std::path::PathBuf;

use lampas_core::GraphicsApi;
use lampas_format::{Category, ChunkSpool, SectionKind, SpoolTarget, ids};
use lampas_model::CommandRun;
use lampas_model::Record as CaptureRecord;

use crate::state::RecordingBuffer;

pub struct CapturePayload {
    pub path: PathBuf,
    pub spool: SpoolTarget,
    pub objects: ChunkSpool,
    pub contents: ChunkSpool,
    pub recordings: Vec<RecordingBuffer>,
    pub frames: ChunkSpool,
}

impl CapturePayload {
    pub fn write(self) -> Result<PathBuf, lampas_format::Error> {
        let started = std::time::Instant::now();
        let Self {
            path,
            spool,
            objects,
            contents,
            mut recordings,
            frames,
        } = self;
        let recordings = encode_recordings(&mut recordings, &spool)?;
        crate::state::account_finalize(started.elapsed());
        let written_started = std::time::Instant::now();
        let sections = vec![
            lampas_format::OwnedSection {
                kind: SectionKind::Objects,
                spool: objects,
            },
            lampas_format::OwnedSection {
                kind: SectionKind::Contents,
                spool: contents,
            },
            lampas_format::OwnedSection {
                kind: SectionKind::Recordings,
                spool: recordings,
            },
            lampas_format::OwnedSection {
                kind: SectionKind::Frames,
                spool: frames,
            },
        ];
        let written = lampas_format::write_owned(&path, GraphicsApi::Vulkan, sections)
            .map(|written| written.path);
        crate::state::account_finalize(written_started.elapsed());
        if std::env::var_os("LAMPAS_CAPTURE_TRACE").is_some() {
            let (drain, gate, join, finalize) = crate::state::overhead_segments();
            let (copied, copied_full) = crate::state::copy_metering();
            let detail = crate::state::copy_detail();
            eprintln!(
                "w capture overhead segments drain {} ms, gate {} ms, join {} ms, finalize {} ms, copies {} MiB of {} MiB full, stitched {} MiB",
                drain as f64 / 1e6,
                gate as f64 / 1e6,
                join as f64 / 1e6,
                finalize as f64 / 1e6,
                copied as f64 / 1048576.0,
                copied_full as f64 / 1048576.0,
                crate::state::stitch_metering() as f64 / 1048576.0
            );
            eprintln!(
                "w capture copy sources buffers {} / {} MiB, memories {} / {} MiB, images {} / {} MiB",
                detail[0].0 as f64 / 1048576.0,
                detail[0].1 as f64 / 1048576.0,
                detail[1].0 as f64 / 1048576.0,
                detail[1].1 as f64 / 1048576.0,
                detail[2].0 as f64 / 1048576.0,
                detail[2].1 as f64 / 1048576.0
            );
        }
        written
    }
}

fn encode_recordings(
    recordings: &mut [RecordingBuffer],
    target: &SpoolTarget,
) -> Result<ChunkSpool, lampas_format::Error> {
    recordings.sort_by_key(|recording| recording.recording);
    let mut spool = ChunkSpool::new(target);
    let mut runs = Vec::with_capacity(recordings.len());
    for recording in recordings.iter_mut() {
        recording.seal();
        recording.flush_blocks();
        let offset = spool.len();
        spool.merge(std::mem::replace(
            &mut recording.stream,
            ChunkSpool::new(target),
        ))?;
        runs.push(CommandRun {
            recording: recording.recording,
            offset,
            commands: recording.commands,
        });
    }
    let payload = CaptureRecord::CommandIndex { runs }
        .encode()
        .map_err(crate::state::record_error)?;
    spool.push(ids::COMMAND_INDEX, Category::Command, &payload)?;
    Ok(spool)
}

pub fn write_reported(payload: CapturePayload) {
    let path = payload.path.clone();
    match payload.write() {
        Ok(_) => crate::host::clear_failure(&path),
        Err(error) => {
            if let Err(journal) = crate::host::publish_failure(&path, &error.to_string()) {
                eprintln!(
                    "w capture failure journal {}: {journal}",
                    crate::host::failure_path(&path).display()
                );
            }
            eprintln!("w capture failed {path}: {error}", path = path.display());
        }
    }
}
