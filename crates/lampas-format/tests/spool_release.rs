use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_format::chunk::ids;
use lampas_format::policy::Category;
use lampas_format::spool::{ChunkSpool, SpoolTarget};
use xxhash_rust::xxh3::Xxh3;

const MIB: usize = 1 << 20;

fn scratch() -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "lampas-spool-release-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn incompressible(bytes: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    let mut data = Vec::with_capacity(bytes);
    while data.len() < bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data.extend_from_slice(&state.to_le_bytes());
    }
    data.truncate(bytes);
    data
}

struct Probe {
    directory: PathBuf,
    bytes: usize,
    samples: Vec<(usize, usize)>,
}

impl Write for Probe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let files = std::fs::read_dir(&self.directory).unwrap().count();
        self.samples.push((self.bytes, files));
        self.bytes += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn spools_spill_in_bounded_parts_and_release_each_part_on_consuming_write() {
    let directory = scratch();
    let target =
        SpoolTarget::beside_limited(&directory.join("capture.lcap"), Some(16 * MIB as u64));
    let mut spool = ChunkSpool::new(&target);
    for seed in [0x63, 0x64] {
        spool
            .push(
                ids::COMMAND,
                Category::Command,
                &incompressible(3 * MIB, seed),
            )
            .unwrap();
    }
    let sizes: Vec<u64> = std::fs::read_dir(&directory)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.metadata().unwrap().len())
        .collect();
    assert!(sizes.len() >= 2);
    assert!(sizes.iter().all(|len| *len <= 4 * MIB as u64));
    drop(spool);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);

    let mut spool = ChunkSpool::new(&target);
    for seed in [0x61, 0x62] {
        spool
            .push(
                ids::COMMAND,
                Category::Command,
                &incompressible(4 * MIB, seed),
            )
            .unwrap();
    }
    let initial = std::fs::read_dir(&directory).unwrap().count();
    assert!(initial >= 2);
    assert!(
        std::fs::read_dir(&directory)
            .unwrap()
            .filter_map(Result::ok)
            .all(|entry| entry.metadata().unwrap().len() <= 4 * MIB as u64)
    );
    let mut probe = Probe {
        directory: directory.clone(),
        bytes: 0,
        samples: Vec::new(),
    };
    let mut hasher = Xxh3::new();
    spool
        .write_to_releasing(&mut probe, &mut hasher)
        .expect("consuming write");
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
    assert_eq!(probe.samples.first().map(|sample| sample.1), Some(initial));
    assert!(probe.samples.iter().any(|sample| sample.1 == 1));
    assert!(probe.bytes >= 8 * MIB);
    std::fs::remove_dir_all(directory).unwrap();
}
