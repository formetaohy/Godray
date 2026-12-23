use godray_core::binary::{Reader, Writer};

use crate::error::Result;

#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureOverhead {
    pub session_nanos: u64,
    pub content_nanos: u64,
    pub content_snapshots: u32,
    pub readback_bytes: u64,
    pub copied_bytes: u64,
    pub copy_full_bytes: u64,
    pub stitch_bytes: u64,
    pub record_nanos: u64,
    pub record_commands: u64,
    pub drain_nanos: u64,
    pub gate_nanos: u64,
    pub join_nanos: u64,
    pub finalize_nanos: u64,
    pub watch_scans: u64,
    pub watch_fast_pages: u64,
    pub watch_slow_pages: u64,
    pub watch_fast_bytes: u64,
    pub watch_slow_bytes: u64,
    pub watch_nanos: u64,
}

impl CaptureOverhead {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u64(self.session_nanos);
        writer.u64(self.content_nanos);
        writer.u32(self.content_snapshots);
        writer.u64(self.readback_bytes);
        writer.u64(self.copied_bytes);
        writer.u64(self.copy_full_bytes);
        writer.u64(self.stitch_bytes);
        writer.u64(self.record_nanos);
        writer.u64(self.record_commands);
        writer.u64(self.drain_nanos);
        writer.u64(self.gate_nanos);
        writer.u64(self.join_nanos);
        writer.u64(self.finalize_nanos);
        writer.u64(self.watch_scans);
        writer.u64(self.watch_fast_pages);
        writer.u64(self.watch_slow_pages);
        writer.u64(self.watch_fast_bytes);
        writer.u64(self.watch_slow_bytes);
        writer.u64(self.watch_nanos);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            session_nanos: reader.u64()?,
            content_nanos: reader.u64()?,
            content_snapshots: reader.u32()?,
            readback_bytes: reader.u64()?,
            copied_bytes: reader.u64()?,
            copy_full_bytes: reader.u64()?,
            stitch_bytes: reader.u64()?,
            record_nanos: reader.u64()?,
            record_commands: reader.u64()?,
            drain_nanos: reader.u64()?,
            gate_nanos: reader.u64()?,
            join_nanos: reader.u64()?,
            finalize_nanos: reader.u64()?,
            watch_scans: reader.u64()?,
            watch_fast_pages: reader.u64()?,
            watch_slow_pages: reader.u64()?,
            watch_fast_bytes: reader.u64()?,
            watch_slow_bytes: reader.u64()?,
            watch_nanos: reader.u64()?,
        })
    }
}
