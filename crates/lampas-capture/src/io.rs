use std::path::PathBuf;
use std::sync::Arc;

use lampas_format::{ChunkSpool, LiveWriter, Section, SectionKind};

pub struct CapturePayload {
    pub path: PathBuf,
    pub content: Arc<LiveWriter>,
    pub objects: ChunkSpool,
    pub recordings: ChunkSpool,
    pub frames: ChunkSpool,
}

impl CapturePayload {
    pub fn write(self) -> Result<PathBuf, lampas_format::Error> {
        let started = std::time::Instant::now();
        let Self {
            path: _,
            content,
            objects,
            recordings,
            frames,
        } = self;
        crate::state::account_finalize(started.elapsed());
        let written_started = std::time::Instant::now();
        let sections = [
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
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
        let written = content.finish(&sections).map(|written| written.path);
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

pub fn write_reported(payload: CapturePayload) -> Result<PathBuf, String> {
    let path = payload.path.clone();
    match payload.write() {
        Ok(written) => {
            crate::host::clear_failure(&path);
            Ok(written)
        }
        Err(error) => {
            let message = error.to_string();
            if let Err(journal) = crate::host::publish_failure(&path, &message) {
                eprintln!(
                    "w capture failure journal {}: {journal}",
                    crate::host::failure_path(&path).display()
                );
            }
            eprintln!("w capture failed {path}: {error}", path = path.display());
            Err(format!("capture could not be written: {error}"))
        }
    }
}
