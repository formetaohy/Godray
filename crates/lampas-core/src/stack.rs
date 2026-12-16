use crate::binary::{Reader, Result, Writer};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StackFrame {
    pub module: String,
    pub offset: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CallStack {
    pub frames: Vec<StackFrame>,
}

impl CallStack {
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.frames.len())?;
        for frame in &self.frames {
            writer.string(&frame.module)?;
            writer.u64(frame.offset);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let count = reader.count()?;
        let mut frames = Vec::with_capacity(count.min(64));
        for _ in 0..count {
            frames.push(StackFrame {
                module: reader.string()?,
                offset: reader.u64()?,
            });
        }
        Ok(Self { frames })
    }
}
