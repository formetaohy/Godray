use xxhash_rust::xxh3::Xxh3;

use crate::section::SectionKind;

const ROOT_MAGIC: &[u8] = b"godray-section-digest-v1";

pub(crate) fn root(
    prefix: &[u8],
    sections: impl IntoIterator<Item = (SectionKind, u64, u64, [u8; 16])>,
) -> [u8; 16] {
    let mut hasher = Xxh3::new();
    hasher.update(ROOT_MAGIC);
    hasher.update(prefix);
    for (kind, chunks, length, digest) in sections {
        hasher.update(&[kind.code()]);
        hasher.update(&chunks.to_le_bytes());
        hasher.update(&length.to_le_bytes());
        hasher.update(&digest);
    }
    hasher.digest128().to_le_bytes()
}

pub(crate) fn empty() -> [u8; 16] {
    xxhash_rust::xxh3::xxh3_128(&[]).to_le_bytes()
}
