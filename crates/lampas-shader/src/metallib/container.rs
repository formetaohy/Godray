use crate::error::Error;

fn malformed(message: &'static str) -> Error {
    Error::MetallibMalformed(message)
}

type Parse<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramType {
    Vertex,
    Fragment,
    Compute,
    Unqualified,
    Visible,
    CoreImage,
    Intersection,
    Mesh,
    Object,
}

impl ProgramType {
    fn parse(value: u8) -> Parse<Self> {
        Ok(match value {
            0 => ProgramType::Vertex,
            1 => ProgramType::Fragment,
            2 => ProgramType::Compute,
            3 => ProgramType::Unqualified,
            4 => ProgramType::Visible,
            5 => ProgramType::CoreImage,
            6 => ProgramType::Intersection,
            7 => ProgramType::Mesh,
            8 => ProgramType::Object,
            other => {
                return Err(Error::MetallibUnsupported(format!(
                    "program type {other} is not known"
                )));
            }
        })
    }
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    pub program: ProgramType,
    pub reflection_data: Option<Vec<u8>>,
    pub bitcode: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct Header {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn at(bytes: &'a [u8], pos: usize) -> Parse<Self> {
        if pos > bytes.len() {
            return Err(malformed("section lies outside the library"));
        }
        Ok(Reader { bytes, pos })
    }

    fn take(&mut self, count: usize) -> Parse<&'a [u8]> {
        let end = self
            .pos
            .checked_add(count)
            .ok_or_else(|| malformed("section size overflow"))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| malformed("section is truncated"))?;
        self.pos = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Parse<[u8; N]> {
        Ok(self
            .take(N)?
            .try_into()
            .expect("slice length matches the array size"))
    }

    fn u8(&mut self) -> Parse<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Parse<u16> {
        Ok(u16::from_le_bytes(self.array::<2>()?))
    }

    fn u32(&mut self) -> Parse<u32> {
        Ok(u32::from_le_bytes(self.array::<4>()?))
    }

    fn u64(&mut self) -> Parse<u64> {
        Ok(u64::from_le_bytes(self.array::<8>()?))
    }
}

pub struct TagGroup {
    pub tags: Vec<(String, Vec<u8>)>,
    pub offsets: Vec<(String, usize)>,
}

impl TagGroup {
    pub fn first(&self, tag: &str) -> Option<&[u8]> {
        self.tags
            .iter()
            .find(|(name, _)| name == tag)
            .map(|(_, value)| value.as_slice())
    }

    pub fn offset_of(&self, tag: &str) -> Option<usize> {
        self.offsets
            .iter()
            .find(|(name, _)| name == tag)
            .map(|(_, offset)| *offset)
    }
}

fn read_tag_group(bytes: &[u8], pos: usize, has_size: bool) -> Parse<(TagGroup, usize)> {
    let mut reader = Reader::at(bytes, pos)?;
    let group_start = pos;
    let mut size_end = None;
    if has_size {
        let size = reader.u32()? as usize;
        size_end = Some((pos, size));
    }
    let mut tags = Vec::new();
    let mut offsets = Vec::new();
    loop {
        let raw_name = reader.take(4)?;
        let name = std::str::from_utf8(raw_name)
            .map_err(|_| malformed("tag name is not ascii"))?
            .to_owned();
        if name == "ENDT" {
            break;
        }
        let wide = matches!(name.as_str(), "RBUF" | "RBUZ" | "SBUF");
        let value_size = if wide {
            reader.u32()? as usize
        } else {
            reader.u16()? as usize
        };
        let value_offset = reader.pos;
        let value = reader.take(value_size)?.to_vec();
        if !tags
            .iter()
            .any(|(existing, _): &(String, Vec<u8>)| existing == &name)
        {
            offsets.push((name.clone(), value_offset));
        }
        tags.push((name, value));
    }
    let end = reader.pos;
    if let Some((start, size)) = size_end {
        let counted = end == start + size;
        let uncounted = end == start + 4 + size;
        if !counted && !uncounted {
            let _ = group_start;
            return Err(malformed("tag group does not match its declared size"));
        }
    }
    Ok((TagGroup { tags, offsets }, end))
}

pub struct Library {
    pub header: Header,
    pub functions: Vec<Function>,
}

fn section_bounds(bytes: &[u8], offset: u64, size: u64) -> Parse<usize> {
    let offset = usize::try_from(offset).map_err(|_| malformed("section offset overflow"))?;
    let size = usize::try_from(size).map_err(|_| malformed("section size overflow"))?;
    if offset > bytes.len() || size > bytes.len() - offset {
        return Err(malformed("section lies outside the library"));
    }
    Ok(offset)
}

fn read_offsets(value: &[u8]) -> Parse<(u64, u64, u64)> {
    if value.len() < 24 {
        return Err(malformed("OFFT tag is truncated"));
    }
    let mut reader = Reader::at(value, 0)?;
    Ok((reader.u64()?, reader.u64()?, reader.u64()?))
}

fn read_version(value: &[u8]) -> Parse<(u16, u16, u16, u16)> {
    if value.len() < 8 {
        return Err(malformed("VERS tag is truncated"));
    }
    let mut reader = Reader::at(value, 0)?;
    Ok((reader.u16()?, reader.u16()?, reader.u16()?, reader.u16()?))
}

fn read_name(value: &[u8]) -> Parse<String> {
    let end = value
        .iter()
        .position(|byte| *byte == 0)
        .ok_or_else(|| malformed("NAME tag is not nul terminated"))?;
    std::str::from_utf8(&value[..end])
        .map(str::to_owned)
        .map_err(|_| malformed("NAME tag is not utf-8"))
}

fn read_section_offset(value: &[u8]) -> Parse<(u64, u64)> {
    if value.len() < 16 {
        return Err(malformed("header extension section tag is truncated"));
    }
    let mut reader = Reader::at(value, 0)?;
    Ok((reader.u64()?, reader.u64()?))
}

fn unpad_reflection(data: &[u8], value_offset: usize) -> Vec<u8> {
    let padding = (16 - value_offset % 16) % 16;
    if padding <= data.len() && data[..padding].iter().all(|byte| *byte == 0) {
        data[padding..].to_vec()
    } else {
        data.to_vec()
    }
}

impl Library {
    pub fn parse(bytes: &[u8]) -> Parse<Library> {
        let mut reader = Reader::at(bytes, 0)?;
        if reader.take(4)? != b"MTLB" {
            return Err(malformed("missing MTLB magic"));
        }
        let major = reader.u16()?;
        let minor = reader.u16()?;
        let patch = reader.u16()?;
        let header = Header {
            major: major & 0x7fff,
            minor,
            patch,
        };
        reader.u8()?;
        reader.u8()?;
        reader.u16()?;
        reader.u8()?;
        reader.u8()?;
        let file_size = reader.u64()?;
        let file_size = usize::try_from(file_size).map_err(|_| malformed("file size overflow"))?;
        if file_size < 88 || file_size > bytes.len() {
            return Err(malformed("library is truncated"));
        }
        let bytes = &bytes[..file_size];
        reader.bytes = bytes;
        let function_list_offset = reader.u64()?;
        let function_list_size = reader.u64()?;
        let public_offset = reader.u64()?;
        let public_size = reader.u64()?;
        let private_offset = reader.u64()?;
        let private_size = reader.u64()?;
        let module_list_offset = reader.u64()?;
        reader.u64()?;

        let function_offset = section_bounds(bytes, function_list_offset, function_list_size)?;
        let function_end = function_offset
            .checked_add(usize::try_from(function_list_size).unwrap_or(usize::MAX))
            .and_then(|end| end.checked_add(4))
            .ok_or_else(|| malformed("function list size overflow"))?;
        let mut functions_reader = Reader::at(bytes, function_offset)?;
        let count = functions_reader.u32()?;
        if count > 1 << 16 {
            return Err(malformed("function count is unreasonable"));
        }
        let mut function_groups = Vec::new();
        let mut cursor = functions_reader.pos;
        for _ in 0..count {
            let (group, end) = read_tag_group(bytes, cursor, true)?;
            function_groups.push(group);
            cursor = end;
        }
        if cursor > function_end {
            return Err(malformed("function list exceeds its declared size"));
        }

        let public_start = usize::try_from(public_offset)
            .map_err(|_| malformed("public metadata offset overflow"))?;
        let header_extension = if cursor < public_start {
            Some(read_tag_group(bytes, cursor, false)?.0)
        } else {
            None
        };

        let public_pos = section_bounds(bytes, public_offset, public_size)?;
        let private_pos = section_bounds(bytes, private_offset, private_size)?;
        let private_start = usize::try_from(private_offset)
            .map_err(|_| malformed("private metadata offset overflow"))?;
        let module_start = usize::try_from(module_list_offset)
            .map_err(|_| malformed("module list offset overflow"))?;
        section_bounds(bytes, module_list_offset, 0)?;
        let mut cursor = public_pos;
        for _ in 0..count {
            let (_, end) = read_tag_group(bytes, cursor, true)?;
            cursor = end;
        }
        if (private_size > 0 || count > 0) && cursor != private_start {
            return Err(malformed(
                "public metadata does not end at the private metadata",
            ));
        }
        let mut cursor = private_pos;
        for _ in 0..count {
            let (_, end) = read_tag_group(bytes, cursor, true)?;
            cursor = end;
        }
        if count > 0 && cursor != module_start {
            return Err(malformed(
                "private metadata does not end at the module list",
            ));
        }

        let mut reflection_groups: Vec<(usize, Vec<u8>)> = Vec::new();
        if let Some(extension) = &header_extension
            && let Some(rlst) = extension.first("RLST")
        {
            let (offset, size) = read_section_offset(rlst)?;
            let rlst_pos = section_bounds(bytes, offset, size)?;
            let rlst_size =
                usize::try_from(size).map_err(|_| malformed("reflection list size overflow"))?;
            let rlst_end = rlst_pos
                .checked_add(rlst_size)
                .ok_or_else(|| malformed("reflection list size overflow"))?;
            let mut list_reader = Reader::at(bytes, rlst_pos)?;
            let reflection_count = list_reader.u32()?;
            if reflection_count > 1 << 16 {
                return Err(malformed("reflection entry count is unreasonable"));
            }
            let mut cursor = list_reader.pos;
            for _ in 0..reflection_count {
                let entry_offset = cursor - rlst_pos;
                let (group, end) = read_tag_group(bytes, cursor, true)?;
                if let Some(rbuf) = group.first("RBUF")
                    && let Some(value_offset) = group.offset_of("RBUF")
                {
                    reflection_groups.push((entry_offset, unpad_reflection(rbuf, value_offset)));
                }
                cursor = end;
            }
            if cursor != rlst_end {
                return Err(malformed(
                    "reflection list does not match its declared size",
                ));
            }
        }

        let mut functions = Vec::new();
        for group in &function_groups {
            let name_value = group
                .first("NAME")
                .ok_or_else(|| malformed("function entry misses its NAME tag"))?;
            let name = read_name(name_value)?;
            let type_value = group
                .first("TYPE")
                .ok_or_else(|| malformed("function entry misses its TYPE tag"))?;
            let program = ProgramType::parse(
                *type_value
                    .first()
                    .ok_or_else(|| malformed("TYPE tag is truncated"))?,
            )?;
            let reflection_data = group.first("RFLT").and_then(|value| {
                let mut reader = Reader::at(value, 0).ok()?;
                let offset = reader.u64().ok()?;
                let offset = usize::try_from(offset).ok()?;
                reflection_groups
                    .iter()
                    .find(|(entry, _)| *entry == offset)
                    .map(|(_, data)| data.clone())
            });
            if let Some(version) = group.first("VERS") {
                read_version(version)?;
            }
            let bitcode = match group.first("OFFT") {
                Some(offt) => {
                    let (_, _, bitcode_offset) = read_offsets(offt)?;
                    let size = match group.first("MDSZ") {
                        Some(value) => {
                            if value.len() < 8 {
                                return Err(malformed("MDSZ tag is truncated"));
                            }
                            u64::from_le_bytes(value[..8].try_into().expect("slice length matches"))
                        }
                        None => 0,
                    };
                    if bitcode_offset > 0 && size > 0 {
                        let start = usize::try_from(bitcode_offset)
                            .map_err(|_| malformed("bitcode offset overflow"))?;
                        let length = usize::try_from(size)
                            .map_err(|_| malformed("bitcode size overflow"))?;
                        let bytes = bytes
                            .get(start..start.saturating_add(length))
                            .ok_or_else(|| malformed("bitcode section lies outside the library"))?;
                        Some(bytes.to_vec())
                    } else {
                        None
                    }
                }
                None => None,
            };
            functions.push(Function {
                name,
                program,
                reflection_data,
                bitcode,
            });
        }

        Ok(Library { header, functions })
    }
}
