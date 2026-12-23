use crate::error::Error;

pub type FlatResult<T> = std::result::Result<T, Error>;

pub fn malformed(message: &'static str) -> Error {
    Error::MetallibMalformed(message)
}

#[derive(Clone, Copy)]
pub struct Buf<'a> {
    pub bytes: &'a [u8],
}

impl<'a> Buf<'a> {
    pub fn read<const N: usize>(&self, pos: usize) -> FlatResult<[u8; N]> {
        let end = pos
            .checked_add(N)
            .ok_or_else(|| malformed("flatbuffer offset overflow"))?;
        let slice = self
            .bytes
            .get(pos..end)
            .ok_or_else(|| malformed("flatbuffer read runs past the end of the buffer"))?;
        Ok(slice
            .try_into()
            .expect("slice length matches the array size"))
    }

    pub fn u8(&self, pos: usize) -> FlatResult<u8> {
        Ok(self.read::<1>(pos)?[0])
    }

    pub fn u16(&self, pos: usize) -> FlatResult<u16> {
        Ok(u16::from_le_bytes(self.read::<2>(pos)?))
    }

    pub fn i32(&self, pos: usize) -> FlatResult<i32> {
        Ok(i32::from_le_bytes(self.read::<4>(pos)?))
    }

    pub fn u32(&self, pos: usize) -> FlatResult<u32> {
        Ok(u32::from_le_bytes(self.read::<4>(pos)?))
    }

    pub fn i64(&self, pos: usize) -> FlatResult<i64> {
        Ok(i64::from_le_bytes(self.read::<8>(pos)?))
    }

    pub fn u64(&self, pos: usize) -> FlatResult<u64> {
        Ok(u64::from_le_bytes(self.read::<8>(pos)?))
    }

    pub fn i8(&self, pos: usize) -> FlatResult<i8> {
        Ok(i8::from_le_bytes(self.read::<1>(pos)?))
    }

    pub fn i16(&self, pos: usize) -> FlatResult<i16> {
        Ok(i16::from_le_bytes(self.read::<2>(pos)?))
    }

    pub fn f32(&self, pos: usize) -> FlatResult<f32> {
        Ok(f32::from_le_bytes(self.read::<4>(pos)?))
    }

    pub fn f64(&self, pos: usize) -> FlatResult<f64> {
        Ok(f64::from_le_bytes(self.read::<8>(pos)?))
    }

    pub fn deref(&self, pos: usize) -> FlatResult<usize> {
        let offset = self.u32(pos)?;
        pos.checked_add(offset as usize)
            .ok_or_else(|| malformed("flatbuffer indirect offset overflows"))
    }

    pub fn string(&self, pos: usize) -> FlatResult<String> {
        let len = self.u32(pos)? as usize;
        let start = pos
            .checked_add(4)
            .ok_or_else(|| malformed("flatbuffer string offset overflow"))?;
        let end = start
            .checked_add(len)
            .and_then(|end| end.checked_add(1))
            .ok_or_else(|| malformed("flatbuffer string length overflow"))?;
        let slice = self
            .bytes
            .get(start..end)
            .ok_or_else(|| malformed("flatbuffer string runs past the end of the buffer"))?;
        if slice[len] != 0 {
            return Err(malformed("flatbuffer string is not nul terminated"));
        }
        std::str::from_utf8(&slice[..len])
            .map(str::to_owned)
            .map_err(|_| malformed("flatbuffer string is not utf-8"))
    }

    pub fn vector(&self, pos: usize, element_size: usize) -> FlatResult<(usize, usize)> {
        let len = self.u32(pos)? as usize;
        let start = pos
            .checked_add(4)
            .ok_or_else(|| malformed("flatbuffer vector offset overflow"))?;
        let span = len
            .checked_mul(element_size)
            .ok_or_else(|| malformed("flatbuffer vector length overflow"))?;
        let end = start
            .checked_add(span)
            .ok_or_else(|| malformed("flatbuffer vector length overflow"))?;
        if end > self.bytes.len() {
            return Err(malformed(
                "flatbuffer vector runs past the end of the buffer",
            ));
        }
        Ok((len, start))
    }

    pub fn root(&self, identifier: [u8; 4]) -> FlatResult<Table<'a>> {
        if self.bytes.len() < 8 || self.bytes[4..8] != identifier {
            return Err(malformed("flatbuffer misses the AIRR file identifier"));
        }
        let pos = self.deref(0)?;
        self.table(pos)
    }

    pub fn table(&self, pos: usize) -> FlatResult<Table<'a>> {
        let back = self.i32(pos)?;
        if back < 0 {
            return Err(malformed("flatbuffer table vtable offset is negative"));
        }
        let vtable = pos
            .checked_sub(back as usize)
            .ok_or_else(|| malformed("flatbuffer table vtable is out of range"))?;
        let vtable_size = self.u16(vtable)? as usize;
        if vtable_size < 4 || !vtable_size.is_multiple_of(2) {
            return Err(malformed("flatbuffer vtable has an invalid size"));
        }
        self.read::<1>(vtable + vtable_size - 1)?;
        let size = self.u16(vtable + 2)? as usize;
        let end = pos
            .checked_add(size)
            .ok_or_else(|| malformed("flatbuffer table size overflow"))?;
        if size < 4 || end > self.bytes.len() {
            return Err(malformed("flatbuffer table has an invalid size"));
        }
        Ok(Table {
            buf: *self,
            pos,
            size,
            vtable,
            vtable_size,
        })
    }
}

pub struct Table<'a> {
    buf: Buf<'a>,
    pos: usize,
    size: usize,
    vtable: usize,
    vtable_size: usize,
}

impl<'a> Table<'a> {
    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn field(&self, id: u16, size: usize) -> FlatResult<Option<usize>> {
        let entry = 4 + 2 * id as usize;
        if entry + 2 > self.vtable_size {
            return Ok(None);
        }
        let offset = self.buf.u16(self.vtable + entry)? as usize;
        if offset == 0 {
            return Ok(None);
        }
        let end = offset
            .checked_add(size)
            .ok_or_else(|| malformed("flatbuffer field offset overflow"))?;
        if offset < 4 || end > self.size {
            return Err(malformed("flatbuffer field lies outside of its table"));
        }
        Ok(Some(self.pos + offset))
    }
}
