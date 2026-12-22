use std::collections::{BTreeMap, BTreeSet};

use lampas_core::ObjectId;
use lampas_model::ContentStage;

use crate::adapter::Error;

pub(crate) trait GeometryCapture {
    fn frame(&self, frame: u32) -> crate::Frame;

    fn content_start(&self, frame: u32, buffer: ObjectId) -> Option<&[u8]>;

    fn replay_buffers(
        &self,
        frame: u32,
        event: u32,
        buffers: &[ObjectId],
    ) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error>;
}

impl GeometryCapture for lampas_direct3d::file::Capture {
    fn frame(&self, frame: u32) -> crate::Frame {
        crate::adapter::direct3d::query_frame(self, frame)
    }

    fn content_start(&self, frame: u32, buffer: ObjectId) -> Option<&[u8]> {
        self.content(frame, buffer, ContentStage::Start)
    }

    fn replay_buffers(
        &self,
        frame: u32,
        event: u32,
        buffers: &[ObjectId],
    ) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
        let outcome = lampas_direct3d::windows::replay(
            self,
            frame,
            &lampas_direct3d::windows::ReplayOptions {
                compare: false,
                validate: false,
                boundary: Some(event.saturating_sub(1)),
                readback: buffers.to_vec(),
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        Ok(outcome.readback)
    }
}

impl GeometryCapture for lampas_direct3d::d3d11::Capture {
    fn frame(&self, frame: u32) -> crate::Frame {
        crate::adapter::direct3d11::query_frame(self, frame)
    }

    fn content_start(&self, frame: u32, buffer: ObjectId) -> Option<&[u8]> {
        self.content(frame, buffer, ContentStage::Start)
    }

    fn replay_buffers(
        &self,
        frame: u32,
        event: u32,
        buffers: &[ObjectId],
    ) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
        let outcome = lampas_direct3d::windows::replay_d3d11(
            self,
            frame,
            &lampas_direct3d::windows::ReplayOptions {
                compare: false,
                validate: false,
                boundary: Some(event.saturating_sub(1)),
                readback: buffers.to_vec(),
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        Ok(outcome.readback)
    }
}

pub(crate) struct EventBuffers<'a> {
    capture: &'a dyn GeometryCapture,
    frame: u32,
    event: u32,
    written: BTreeSet<ObjectId>,
    contents: BTreeMap<ObjectId, Vec<u8>>,
}

impl<'a> EventBuffers<'a> {
    pub(crate) fn new(capture: &'a dyn GeometryCapture, frame: u32, event: u32) -> Self {
        let query = capture.frame(frame);
        let mut written = BTreeSet::new();
        for candidate in &query.events {
            if candidate.id >= event {
                continue;
            }
            for access in &candidate.accesses {
                if access.access.is_write() {
                    written.insert(access.resource);
                }
            }
        }
        Self {
            capture,
            frame,
            event,
            written,
            contents: BTreeMap::new(),
        }
    }

    pub(crate) fn ensure(&mut self, buffers: &[ObjectId]) -> Result<(), Error> {
        let mut replayed = Vec::new();
        for &buffer in buffers {
            if self.contents.contains_key(&buffer) || replayed.contains(&buffer) {
                continue;
            }
            if self.written.contains(&buffer) {
                replayed.push(buffer);
            } else {
                let data =
                    self.capture
                        .content_start(self.frame, buffer)
                        .ok_or(Error::GeometryQuery(
                            crate::geometry::Error::MissingBufferContent { buffer },
                        ))?;
                self.contents.insert(buffer, data.to_vec());
            }
        }
        if replayed.is_empty() {
            return Ok(());
        }
        let readback = self
            .capture
            .replay_buffers(self.frame, self.event, &replayed)?;
        self.contents.extend(readback);
        for buffer in replayed {
            if !self.contents.contains_key(&buffer) {
                return Err(Error::GeometryQuery(
                    crate::geometry::Error::MissingBufferContent { buffer },
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn data(&self, buffer: ObjectId) -> Result<&[u8], Error> {
        self.contents
            .get(&buffer)
            .map(Vec::as_slice)
            .ok_or(Error::GeometryQuery(
                crate::geometry::Error::MissingBufferContent { buffer },
            ))
    }
}

pub(crate) fn geometry_contents(
    buffers: &mut EventBuffers<'_>,
    input: &crate::geometry::Input,
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let ranges = input.ranges();
    buffers.ensure(&ranges)?;
    let mut contents = BTreeMap::new();
    for buffer in ranges {
        contents.insert(buffer, buffers.data(buffer)?.to_vec());
    }
    Ok(contents)
}
