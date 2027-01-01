use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

pub const DEDUP_BLOCK_BYTES: u64 = godray_model::vulkan::manifest::DEDUP_BLOCK_BYTES;

const DEDUP_SHARDS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct KeyToken(u64);

struct ResolvedKeys {
    keys: HashMap<KeyToken, [u8; 16]>,
}

pub fn allocate_token() -> KeyToken {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    KeyToken(NEXT.fetch_add(1, Ordering::Relaxed))
}

fn resolved() -> &'static Mutex<ResolvedKeys> {
    static RESOLVED: OnceLock<Mutex<ResolvedKeys>> = OnceLock::new();
    RESOLVED.get_or_init(|| {
        Mutex::new(ResolvedKeys {
            keys: HashMap::new(),
        })
    })
}

pub fn publish_key(token: KeyToken, key: [u8; 16]) {
    let mut state = resolved()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(previous) = state.keys.insert(token, key) {
        assert_eq!(
            previous, key,
            "godray pending key token {token:?} resolved to two different hashes"
        );
    }
}

pub fn resolve_key(token: KeyToken) -> [u8; 16] {
    resolved()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .keys
        .get(&token)
        .copied()
        .unwrap_or_else(|| {
            panic!("godray key token {token:?} was never resolved before its successor encoded")
        })
}

pub struct DedupTable {
    shards: [Mutex<HashSet<[u8; 16]>>; DEDUP_SHARDS],
}

impl DedupTable {
    fn new() -> Self {
        Self {
            shards: std::array::from_fn(|_| Mutex::new(HashSet::new())),
        }
    }

    pub fn insert_if_new(&self, key: &[u8; 16]) -> bool {
        self.shards[key[0] as usize % DEDUP_SHARDS]
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(*key)
    }

    pub fn remove(&self, key: &[u8; 16]) {
        self.shards[key[0] as usize % DEDUP_SHARDS]
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }

    fn clear(&self) {
        for shard in &self.shards {
            shard
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }
    }
}

pub fn dedup_table() -> &'static DedupTable {
    static TABLE: OnceLock<DedupTable> = OnceLock::new();
    TABLE.get_or_init(DedupTable::new)
}

pub fn reset() {
    dedup_table().clear();
    resolved()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .keys
        .clear();
}
