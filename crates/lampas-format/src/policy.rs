use std::cell::RefCell;
use std::io::Write;

pub const LONG_DISTANCE_MIN_BYTES: usize = 1 << 20;
pub const WINDOW_LOG: u32 = 27;
const SAMPLE_BYTES: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Policy {
    pub level: i32,
    pub threshold: usize,
    pub long_distance: bool,
}

const COMMAND: Policy = Policy {
    level: 3,
    threshold: 96,
    long_distance: false,
};
const GEOMETRY: Policy = Policy {
    level: 3,
    threshold: 512,
    long_distance: true,
};
const TEXTURE: Policy = Policy {
    level: 3,
    threshold: 4096,
    long_distance: false,
};
const METADATA: Policy = Policy {
    level: 6,
    threshold: 96,
    long_distance: false,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Command,
    Geometry,
    Texture,
    Metadata,
}

impl Category {
    pub const fn policy(self) -> Policy {
        match self {
            Self::Command => COMMAND,
            Self::Geometry => GEOMETRY,
            Self::Texture => TEXTURE,
            Self::Metadata => METADATA,
        }
    }

    pub const fn code(self) -> u8 {
        match self {
            Self::Command => 0,
            Self::Geometry => 1,
            Self::Texture => 2,
            Self::Metadata => 3,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Command),
            1 => Some(Self::Geometry),
            2 => Some(Self::Texture),
            3 => Some(Self::Metadata),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Geometry => "geometry",
            Self::Texture => "texture",
            Self::Metadata => "metadata",
        }
    }

    pub const ALL: [Category; 4] = [
        Category::Command,
        Category::Geometry,
        Category::Texture,
        Category::Metadata,
    ];
}

struct Compressor {
    category: Category,
    level: i32,
    long_distance: bool,
    window_log: u32,
    inner: zstd::bulk::Compressor<'static>,
}

thread_local! {
    static COMPRESSORS: RefCell<Vec<Compressor>> = const { RefCell::new(Vec::new()) };
}

pub fn window_log_for(payload_len: usize) -> u32 {
    let mut log = 10u32;
    let mut capacity = 1usize << log;
    while capacity < payload_len && log < WINDOW_LOG {
        capacity <<= 1;
        log += 1;
    }
    log
}

fn with_compressor<T>(
    category: Category,
    level: i32,
    long_distance: bool,
    window_log: u32,
    apply: impl FnOnce(&mut zstd::bulk::Compressor<'static>) -> std::io::Result<T>,
) -> std::io::Result<T> {
    COMPRESSORS.with(|slot| {
        let mut compressors = slot.borrow_mut();
        let position = compressors.iter().position(|entry| {
            entry.category == category
                && entry.level == level
                && entry.long_distance == long_distance
        });
        let index = match position {
            Some(index) => {
                let entry = &mut compressors[index];
                if long_distance && entry.window_log != window_log {
                    entry.inner.window_log(window_log)?;
                    entry.window_log = window_log;
                }
                index
            }
            None => {
                let mut inner = zstd::bulk::Compressor::new(level)?;
                inner.include_checksum(false)?;
                if long_distance {
                    inner.long_distance_matching(true)?;
                    inner.window_log(window_log)?;
                }
                compressors.push(Compressor {
                    category,
                    level,
                    long_distance,
                    window_log,
                    inner,
                });
                compressors.len() - 1
            }
        };
        apply(&mut compressors[index].inner)
    })
}

fn append_range(parts: &[&[u8]], start: usize, len: usize, out: &mut Vec<u8>) {
    if len == 0 {
        return;
    }
    let end = start.saturating_add(len);
    let mut offset = 0usize;
    for part in parts {
        let part_end = offset.saturating_add(part.len());
        if part_end > start && offset < end {
            let from = start.saturating_sub(offset).min(part.len());
            let to = (end - offset).min(part.len());
            if to > from {
                out.extend_from_slice(&part[from..to]);
            }
        }
        if part_end >= end {
            break;
        }
        offset = part_end;
    }
}

fn sample_parts(parts: &[&[u8]], total: usize) -> Vec<u8> {
    let mut sample = Vec::with_capacity(SAMPLE_BYTES.min(total));
    if total == 0 {
        return sample;
    }
    let take = SAMPLE_BYTES.min(total);
    if total <= take {
        append_range(parts, 0, total, &mut sample);
        return sample;
    }
    let chunk = take / 3;
    let tail = take - 2 * chunk;
    append_range(parts, 0, chunk, &mut sample);
    append_range(
        parts,
        (total / 2).saturating_sub(chunk / 2),
        chunk,
        &mut sample,
    );
    append_range(parts, total.saturating_sub(tail), tail, &mut sample);
    sample
}

fn sample_ratio(parts: &[&[u8]], total: usize) -> std::io::Result<Option<f32>> {
    let sample = sample_parts(parts, total);
    if sample.is_empty() {
        return Ok(None);
    }
    let compressed = zstd::bulk::compress(&sample, 1)?;
    if compressed.len() >= sample.len() {
        return Ok(None);
    }
    Ok(Some(compressed.len() as f32 / sample.len() as f32))
}

fn adaptive_level(category: Category, total: usize, ratio: f32) -> i32 {
    match category {
        Category::Metadata => 6,
        Category::Command => {
            if total >= 64 * 1024 {
                5
            } else {
                6
            }
        }
        Category::Geometry => {
            if total >= LONG_DISTANCE_MIN_BYTES {
                3
            } else {
                5
            }
        }
        Category::Texture => {
            if total >= LONG_DISTANCE_MIN_BYTES && ratio <= 0.25 {
                1
            } else {
                5
            }
        }
    }
}

fn plan(category: Category, parts: &[&[u8]], total: usize) -> std::io::Result<Option<(i32, bool)>> {
    let policy = category.policy();
    if total < policy.threshold {
        return Ok(None);
    }
    let Some(ratio) = sample_ratio(parts, total)? else {
        return Ok(None);
    };
    let long_distance = policy.long_distance && total >= LONG_DISTANCE_MIN_BYTES;
    Ok(Some((
        adaptive_level(category, total, ratio),
        long_distance,
    )))
}

pub fn compress(category: Category, payload: &[u8]) -> std::io::Result<Option<Vec<u8>>> {
    let Some((level, long_distance)) = plan(category, &[payload], payload.len())? else {
        return Ok(None);
    };
    let window_log = window_log_for(payload.len());
    let compressed = with_compressor(category, level, long_distance, window_log, |inner| {
        inner.compress(payload)
    })?;
    Ok((compressed.len() < payload.len()).then_some(compressed))
}

pub fn compress_parts(category: Category, parts: &[&[u8]]) -> std::io::Result<Option<Vec<u8>>> {
    let total = parts.iter().map(|part| part.len()).sum::<usize>();
    let Some((level, long_distance)) = plan(category, parts, total)? else {
        return Ok(None);
    };
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), level)?;
    encoder.include_checksum(false)?;
    if long_distance {
        encoder.long_distance_matching(true)?;
        encoder.window_log(window_log_for(total))?;
    }
    for part in parts {
        encoder.write_all(part)?;
    }
    let compressed = encoder.finish()?;
    Ok((compressed.len() < total).then_some(compressed))
}
