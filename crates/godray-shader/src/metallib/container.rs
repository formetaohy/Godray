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

fn read_u16(bytes: &[u8], offset: usize) -> Parse<u16> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| malformed("file is truncated"))?;
    Ok(u16::from_le_bytes(slice.try_into().expect("two bytes")))
}

fn read_u32_at(bytes: &[u8], offset: usize) -> Parse<u32> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| malformed("file is truncated"))?;
    Ok(u32::from_le_bytes(slice.try_into().expect("four bytes")))
}

fn read_u64_at(bytes: &[u8], offset: usize) -> Parse<u64> {
    let slice = bytes
        .get(offset..offset + 8)
        .ok_or_else(|| malformed("file is truncated"))?;
    Ok(u64::from_le_bytes(slice.try_into().expect("eight bytes")))
}

type RelocatedSlice = ((usize, usize), (usize, usize, Vec<u8>));

struct FunctionTags {
    bitcode_offset: usize,
    mdsz_offset: Option<usize>,
    hash_offset: Option<usize>,
    hash_length: usize,
    slice: (usize, usize),
}

fn function_tag_locations(
    bytes: &[u8],
    function_list: usize,
) -> Parse<Vec<(String, FunctionTags)>> {
    let count = read_u32_at(bytes, function_list)? as usize;
    if count > 1 << 16 {
        return Err(malformed("function count is unreasonable"));
    }
    let mut cursor = function_list + 4;
    let mut functions = Vec::new();
    for _ in 0..count {
        let _size = read_u32_at(bytes, cursor)?;
        let mut position = cursor + 4;
        let mut name = String::new();
        let mut offt = None;
        let mut mdsz_value = None;
        let mut mdsz = 0u64;
        let mut hash = None;
        let mut hash_length = 0usize;
        loop {
            let tag = bytes
                .get(position..position + 4)
                .ok_or_else(|| malformed("function tag is truncated"))?;
            let tag_name = std::str::from_utf8(tag)
                .map_err(|_| malformed("function tag name is not ascii"))?
                .to_owned();
            position += 4;
            if tag_name == "ENDT" {
                break;
            }
            let wide = matches!(tag_name.as_str(), "RBUF" | "RBUZ" | "SBUF");
            let length = if wide {
                let value = read_u32_at(bytes, position)? as usize;
                position += 4;
                value
            } else {
                let value = read_u16(bytes, position)? as usize;
                position += 2;
                value
            };
            let value_start = position;
            let value_end = value_start
                .checked_add(length)
                .filter(|end| *end <= bytes.len())
                .ok_or_else(|| malformed("function tag value is truncated"))?;
            let value = &bytes[value_start..value_end];
            match tag_name.as_str() {
                "NAME" => {
                    let end = value
                        .iter()
                        .position(|byte| *byte == 0)
                        .unwrap_or(value.len());
                    name = String::from_utf8_lossy(&value[..end]).into_owned();
                }
                "OFFT" if value.len() >= 24 => {
                    let offset =
                        u64::from_le_bytes(value[16..24].try_into().expect("eight bytes")) as usize;
                    offt = Some((value_start, offset));
                }
                "MDSZ" if value.len() >= 8 => {
                    mdsz = u64::from_le_bytes(value[0..8].try_into().expect("eight bytes"));
                    mdsz_value = Some(value_start);
                }
                "HASH" => {
                    hash = Some(value_start);
                    hash_length = value.len();
                }
                _ => {}
            }
            position = value_end;
        }
        cursor = position;
        let (offt_value, bitcode_offset) =
            offt.ok_or_else(|| malformed("function group misses OFFT"))?;
        let size = usize::try_from(mdsz).map_err(|_| malformed("bitcode size overflow"))?;
        functions.push((
            name,
            FunctionTags {
                bitcode_offset: offt_value,
                mdsz_offset: mdsz_value,
                hash_offset: hash,
                hash_length,
                slice: (bitcode_offset, size),
            },
        ));
    }
    Ok(functions)
}

fn wrap_bitcode(original: &[u8], raw: &[u8]) -> Vec<u8> {
    if original.len() >= 20 && original.starts_with(&[0xDE, 0xC0, 0x17, 0x0B]) {
        let offset = u32::from_le_bytes(original[8..12].try_into().expect("four bytes")) as usize;
        let mut header = original[..offset.max(20).min(original.len())].to_vec();
        let size = u32::try_from(raw.len()).expect("bitcode size fits u32");
        header[12..16].copy_from_slice(&size.to_le_bytes());
        let mut out = header;
        out.extend_from_slice(raw);
        out
    } else {
        raw.to_vec()
    }
}

pub fn replace_bitcode(data: &[u8], function: &str, bitcode: &[u8]) -> Parse<Vec<u8>> {
    use sha2::{Digest, Sha256};

    if data.len() < 88 || &data[..4] != b"MTLB" {
        return Err(malformed("missing MTLB magic"));
    }
    let file_size =
        usize::try_from(read_u64_at(data, 16)?).map_err(|_| malformed("file size overflow"))?;
    if file_size > data.len() || file_size < 88 {
        return Err(malformed("library is truncated"));
    }
    let data = &data[..file_size];
    let function_list = usize::try_from(read_u64_at(data, 24)?)
        .map_err(|_| malformed("function list offset overflow"))?;
    let functions = function_tag_locations(data, function_list)?;
    let Some((_, target)) = functions.iter().find(|(name, _)| name == function) else {
        return Err(malformed("library has no requested function"));
    };
    let target_slice = target.slice;
    let wrapped = wrap_bitcode(
        data.get(target_slice.0..target_slice.0 + target_slice.1)
            .ok_or_else(|| malformed("bitcode slice is out of bounds"))?,
        bitcode,
    );
    let mut unique: Vec<(usize, usize)> = functions
        .iter()
        .filter(|(_, tags)| tags.slice.1 > 0)
        .map(|(_, tags)| tags.slice)
        .collect();
    unique.sort_by_key(|(start, size)| (*start, *size));
    unique.dedup();
    if unique.is_empty() {
        return Err(malformed("library carries no bitcode"));
    }
    let min_start = unique.iter().map(|(start, _)| *start).min().unwrap_or(0);
    let max_end = unique
        .iter()
        .map(|(start, size)| start.saturating_add(*size))
        .max()
        .unwrap_or(0);
    let header_section = usize::try_from(read_u64_at(data, 72)?).unwrap_or(0);
    let section_base = if header_section > 0 && header_section <= min_start {
        header_section
    } else {
        min_start
    };
    let mut section = data
        .get(section_base..min_start)
        .ok_or_else(|| malformed("bitcode section prefix is invalid"))?
        .to_vec();
    let mut previous_end = min_start;
    let mut relocated: Vec<RelocatedSlice> = Vec::new();
    for (start, size) in unique {
        if start > previous_end {
            section.extend_from_slice(
                data.get(previous_end..start)
                    .ok_or_else(|| malformed("bitcode section gap is invalid"))?,
            );
        }
        let old = data
            .get(start..start + size)
            .ok_or_else(|| malformed("bitcode slice is out of bounds"))?;
        let bytes = if (start, size) == target_slice {
            wrapped.clone()
        } else {
            old.to_vec()
        };
        let new_start = section_base + section.len();
        let new_len = bytes.len();
        section.extend_from_slice(&bytes);
        previous_end = start + size;
        relocated.push(((start, size), (new_start, new_len, bytes)));
    }
    if max_end < file_size {
        section.extend_from_slice(
            data.get(max_end..file_size)
                .ok_or_else(|| malformed("library tail is invalid"))?,
        );
    }
    let mut out = Vec::with_capacity(section_base + section.len());
    out.extend_from_slice(&data[..section_base]);
    out.extend_from_slice(&section);
    let new_file_size = out.len() as u64;
    let new_section_size = section.len() as u64;
    out[16..24].copy_from_slice(&new_file_size.to_le_bytes());
    out[80..88].copy_from_slice(&new_section_size.to_le_bytes());
    for (_, tags) in &functions {
        let Some((_, (new_start, new_len, bytes))) =
            relocated.iter().find(|(old, _)| *old == tags.slice)
        else {
            continue;
        };
        out[tags.bitcode_offset + 16..tags.bitcode_offset + 24]
            .copy_from_slice(&(*new_start as u64).to_le_bytes());
        if let Some(mdsz) = tags.mdsz_offset {
            out[mdsz..mdsz + 8].copy_from_slice(&(*new_len as u64).to_le_bytes());
        }
        if let Some(hash) = tags.hash_offset
            && tags.hash_length == 32
        {
            let digest = Sha256::digest(bytes);
            out[hash..hash + 32].copy_from_slice(&digest);
        }
    }
    Ok(out)
}
