use godray_core::binary::{Reader, Writer};

use crate::error::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Box3D {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}

impl Box3D {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.u32(self.left);
        writer.u32(self.top);
        writer.u32(self.front);
        writer.u32(self.right);
        writer.u32(self.bottom);
        writer.u32(self.back);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            left: reader.u32()?,
            top: reader.u32()?,
            front: reader.u32()?,
            right: reader.u32()?,
            bottom: reader.u32()?,
            back: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub top_left_x: f32,
    pub top_left_y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

impl Viewport {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.f32(self.top_left_x);
        writer.f32(self.top_left_y);
        writer.f32(self.width);
        writer.f32(self.height);
        writer.f32(self.min_depth);
        writer.f32(self.max_depth);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            top_left_x: reader.f32()?,
            top_left_y: reader.f32()?,
            width: reader.f32()?,
            height: reader.f32()?,
            min_depth: reader.f32()?,
            max_depth: reader.f32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub(crate) fn encode(self, writer: &mut Writer) {
        writer.i32(self.left);
        writer.i32(self.top);
        writer.i32(self.right);
        writer.i32(self.bottom);
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            left: reader.i32()?,
            top: reader.i32()?,
            right: reader.i32()?,
            bottom: reader.i32()?,
        })
    }
}
