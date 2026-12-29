use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_model::ContentStage;

use crate::adapter::Error;

pub(crate) trait GeometryCapture {
    fn content(&self, frame: u32, buffer: ObjectId, stage: ContentStage) -> Option<&[u8]>;

    fn replay_buffers(
        &self,
        frame: u32,
        event: u32,
        buffers: &[ObjectId],
    ) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error>;
}

impl GeometryCapture for godray_direct3d::file::Capture {
    fn content(&self, frame: u32, buffer: ObjectId, stage: ContentStage) -> Option<&[u8]> {
        self.content(frame, buffer, stage)
    }

    fn replay_buffers(
        &self,
        frame: u32,
        event: u32,
        buffers: &[ObjectId],
    ) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
        let outcome = godray_direct3d::windows::replay(
            self,
            frame,
            &godray_direct3d::windows::ReplayOptions {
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

impl GeometryCapture for godray_direct3d::d3d11::Capture {
    fn content(&self, frame: u32, buffer: ObjectId, stage: ContentStage) -> Option<&[u8]> {
        self.content(frame, buffer, stage)
    }

    fn replay_buffers(
        &self,
        frame: u32,
        event: u32,
        buffers: &[ObjectId],
    ) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
        let outcome = godray_direct3d::windows::replay_d3d11(
            self,
            frame,
            &godray_direct3d::windows::ReplayOptions {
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

impl GeometryCapture for godray_metal::file::Capture {
    fn content(&self, frame: u32, buffer: ObjectId, stage: ContentStage) -> Option<&[u8]> {
        self.content(frame, buffer, stage)
    }

    fn replay_buffers(
        &self,
        frame: u32,
        event: u32,
        buffers: &[ObjectId],
    ) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
        if event <= 1 {
            return Err(Error::UnsupportedQuery(format!(
                "buffer contents before event {event} require a captured start snapshot"
            )));
        }
        let mut contents = BTreeMap::new();
        for &buffer in buffers {
            let data = godray_metal::event_content(self, frame, event - 1, buffer, false)
                .map_err(|error| {
                    Error::UnsupportedQuery(format!(
                        "Metal buffer {} before event {event} replay failed: {error}",
                        buffer.raw()
                    ))
                })?
                .data;
            contents.insert(buffer, data);
        }
        Ok(contents)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct BufferWriteSpans {
    first: BTreeMap<ObjectId, usize>,
    last: BTreeMap<ObjectId, usize>,
}

impl BufferWriteSpans {
    pub(crate) fn from_query(query: &crate::Frame) -> Self {
        let mut first = BTreeMap::new();
        let mut last = BTreeMap::new();
        for (position, event) in query.events.iter().enumerate() {
            for access in &event.accesses {
                if !access.access.is_write() {
                    continue;
                }
                first.entry(access.resource).or_insert(position);
                last.insert(access.resource, position);
            }
        }
        Self { first, last }
    }

    pub(crate) fn position(query: &crate::Frame, event: u32) -> Option<usize> {
        query.events.iter().position(|entry| entry.id == event)
    }

    fn content_stage(&self, buffer: ObjectId, position: usize) -> Option<ContentStage> {
        let Some(&first) = self.first.get(&buffer) else {
            return Some(ContentStage::Start);
        };
        if first >= position {
            return Some(ContentStage::Start);
        }
        let last = *self.last.get(&buffer)?;
        (last < position).then_some(ContentStage::End)
    }
}

pub(crate) struct EventBuffers<'a> {
    capture: &'a dyn GeometryCapture,
    frame: u32,
    event: u32,
    position: usize,
    writes: &'a BufferWriteSpans,
    replayed: BTreeMap<ObjectId, Vec<u8>>,
    allow_replay: bool,
}

impl<'a> EventBuffers<'a> {
    pub(crate) fn new(
        capture: &'a dyn GeometryCapture,
        frame: u32,
        event: u32,
        position: usize,
        writes: &'a BufferWriteSpans,
    ) -> Self {
        Self {
            capture,
            frame,
            event,
            position,
            writes,
            replayed: BTreeMap::new(),
            allow_replay: true,
        }
    }

    pub(crate) fn static_only(
        capture: &'a dyn GeometryCapture,
        frame: u32,
        event: u32,
        position: usize,
        writes: &'a BufferWriteSpans,
    ) -> Self {
        Self {
            capture,
            frame,
            event,
            position,
            writes,
            replayed: BTreeMap::new(),
            allow_replay: false,
        }
    }

    fn content_for(&self, buffer: ObjectId) -> Option<&[u8]> {
        if let Some(data) = self.replayed.get(&buffer) {
            return Some(data);
        }
        if let Some(stage) = self.writes.content_stage(buffer, self.position)
            && let Some(data) = self.capture.content(self.frame, buffer, stage)
        {
            return Some(data);
        }
        if self.allow_replay {
            return None;
        }
        let start = self
            .capture
            .content(self.frame, buffer, ContentStage::Start)?;
        let end = self
            .capture
            .content(self.frame, buffer, ContentStage::End)?;
        (start == end).then_some(start)
    }

    pub(crate) fn ensure(&mut self, buffers: &[ObjectId]) -> Result<(), Error> {
        let mut replayed = Vec::new();
        for &buffer in buffers {
            if self.replayed.contains_key(&buffer) || replayed.contains(&buffer) {
                continue;
            }
            if self.content_for(buffer).is_some() {
                continue;
            }
            replayed.push(buffer);
        }
        if replayed.is_empty() {
            return Ok(());
        }
        if !self.allow_replay {
            return Err(Error::GeometryQuery(
                crate::geometry::Error::MissingBufferContent {
                    buffer: replayed[0],
                },
            ));
        }
        let readback = self
            .capture
            .replay_buffers(self.frame, self.event, &replayed)?;
        for buffer in replayed {
            let Some(data) = readback.get(&buffer) else {
                return Err(Error::GeometryQuery(
                    crate::geometry::Error::MissingBufferContent { buffer },
                ));
            };
            self.replayed.insert(buffer, data.clone());
        }
        Ok(())
    }

    pub(crate) fn data(&self, buffer: ObjectId) -> Result<&[u8], Error> {
        self.content_for(buffer).ok_or(Error::GeometryQuery(
            crate::geometry::Error::MissingBufferContent { buffer },
        ))
    }
}
