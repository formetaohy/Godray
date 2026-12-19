use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AnnotationTarget {
    Capture,
    Frame(u32),
    Event { frame: u32, event: u32 },
    Object(ObjectId),
}

impl AnnotationTarget {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::Capture => writer.u8(0),
            Self::Frame(frame) => {
                writer.u8(1);
                writer.u32(frame);
            }
            Self::Event { frame, event } => {
                writer.u8(2);
                writer.u32(frame);
                writer.u32(event);
            }
            Self::Object(object) => {
                writer.u8(3);
                writer.u32(object.raw());
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Capture),
            1 => Ok(Self::Frame(reader.u32()?)),
            2 => Ok(Self::Event {
                frame: reader.u32()?,
                event: reader.u32()?,
            }),
            3 => Ok(Self::Object(ObjectId::from_raw(reader.u32()?))),
            value => Err(Error::UnknownTag {
                kind: "annotation target",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Annotation {
    pub bookmark: bool,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnnotationRecord {
    Bookmark {
        target: AnnotationTarget,
        bookmarked: bool,
    },
    Note {
        target: AnnotationTarget,
        note: String,
    },
    Rename {
        object: ObjectId,
        name: String,
    },
}

impl AnnotationRecord {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut writer = Writer::new();
        match self {
            Self::Bookmark { target, bookmarked } => {
                writer.u8(0);
                target.encode(&mut writer);
                writer.bool(*bookmarked);
            }
            Self::Note { target, note } => {
                writer.u8(1);
                target.encode(&mut writer);
                writer.string(note)?;
            }
            Self::Rename { object, name } => {
                writer.u8(2);
                writer.u32(object.raw());
                writer.string(name)?;
            }
        }
        Ok(writer.finish())
    }

    pub fn decode(data: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(data);
        let record = match reader.u8()? {
            0 => Self::Bookmark {
                target: AnnotationTarget::decode(&mut reader)?,
                bookmarked: reader.bool()?,
            },
            1 => Self::Note {
                target: AnnotationTarget::decode(&mut reader)?,
                note: reader.string()?,
            },
            2 => Self::Rename {
                object: ObjectId::from_raw(reader.u32()?),
                name: reader.string()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "annotation record",
                    value: u32::from(value),
                });
            }
        };
        reader.finish()?;
        Ok(record)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Annotations {
    entries: BTreeMap<AnnotationTarget, Annotation>,
    renames: BTreeMap<ObjectId, String>,
}

impl Annotations {
    pub fn apply(&mut self, record: &AnnotationRecord) {
        match record {
            AnnotationRecord::Bookmark { target, bookmarked } => {
                if *bookmarked {
                    self.entries.entry(*target).or_default().bookmark = true;
                } else if let Some(entry) = self.entries.get_mut(target) {
                    entry.bookmark = false;
                    if entry.note.is_empty() {
                        self.entries.remove(target);
                    }
                }
            }
            AnnotationRecord::Note { target, note } => {
                if note.is_empty() {
                    if let Some(entry) = self.entries.get_mut(target) {
                        entry.note.clear();
                        if !entry.bookmark {
                            self.entries.remove(target);
                        }
                    }
                } else {
                    self.entries.entry(*target).or_default().note = note.clone();
                }
            }
            AnnotationRecord::Rename { object, name } => {
                if name.is_empty() {
                    self.renames.remove(object);
                } else {
                    self.renames.insert(*object, name.clone());
                }
            }
        }
    }

    pub fn entries(&self) -> &BTreeMap<AnnotationTarget, Annotation> {
        &self.entries
    }

    pub fn renames(&self) -> &BTreeMap<ObjectId, String> {
        &self.renames
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.renames.is_empty()
    }
}
