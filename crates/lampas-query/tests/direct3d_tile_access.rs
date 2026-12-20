use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_direct3d::d3d11;
use lampas_direct3d::file::{Capture, write};
use lampas_format::reader::Verification;
use lampas_model::direct3d as md;
use lampas_model::direct3d11 as md11;

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lampas-query-tile-access-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn buffer(value: ObjectId, name: &str, size: u64) -> md::Record {
    md::Record::Resource {
        id: value,
        created: 1,
        resource: md::ResourceDesc {
            name: name.to_owned(),
            heap: md::HeapType::Default,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: md::ResourceKind::Buffer { size },
            placement: md::ResourcePlacement::Committed,
        },
    }
}

fn tile_start() -> md::TileCoordinate {
    md::TileCoordinate {
        x: 0,
        y: 0,
        z: 0,
        subresource: 0,
    }
}

fn tile_region() -> md::TileRegionSize {
    md::TileRegionSize {
        num_tiles: 2,
        use_box: false,
        width: 0,
        height: 0,
        depth: 0,
    }
}

fn tile_command(async_copy: bool, flags: u32) -> md::Command {
    if async_copy {
        md::Command::CopyTilesAsync {
            resource: id(1),
            start: tile_start(),
            region_size: tile_region(),
            buffer: id(2),
            buffer_offset: 0,
            flags,
        }
    } else {
        md::Command::CopyTiles {
            resource: id(1),
            start: tile_start(),
            region_size: tile_region(),
            buffer: id(2),
            buffer_offset: 0,
            flags,
        }
    }
}

#[test]
fn tile_copies_follow_their_direction_flags() {
    let scratch = Scratch::new("direction");
    let commands = vec![
        tile_command(true, 2),
        tile_command(true, 4),
        tile_command(true, 0),
        tile_command(false, 2),
        tile_command(false, 4),
        tile_command(false, 0),
    ];
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        buffer(id(1), "tiled", 131072),
        buffer(id(2), "linear", 131072),
        md::Record::Queue {
            id: id(20),
            queue: md::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md::Record::FrameBegin(1),
        md::Record::Submission {
            frame: 1,
            submission: md::Submission::Execute {
                queue: id(20),
                commands,
            },
        },
        md::Record::FrameEnd(1),
    ];
    let path = scratch.dir.join("tiles.lcap");
    write(&path, &records).unwrap();
    let capture = Capture::load(&path, Verification::Complete).unwrap();
    let query = lampas_query::adapter::direct3d::query_frame(&capture, 1);
    let accesses = |index: usize| -> Vec<(ObjectId, lampas_query::Access)> {
        query.events[index]
            .accesses
            .iter()
            .map(|access| (access.resource, access.access))
            .collect()
    };
    let write_tiled = vec![
        (id(2), lampas_query::Access::Read),
        (id(1), lampas_query::Access::Write),
    ];
    let write_linear = vec![
        (id(1), lampas_query::Access::Read),
        (id(2), lampas_query::Access::Write),
    ];
    let unknown = vec![
        (id(1), lampas_query::Access::ReadWrite),
        (id(2), lampas_query::Access::ReadWrite),
    ];
    assert_eq!(accesses(0), write_tiled);
    assert_eq!(accesses(1), write_linear);
    assert_eq!(accesses(2), unknown);
    assert_eq!(accesses(3), write_tiled);
    assert_eq!(accesses(4), write_linear);
    assert_eq!(accesses(5), unknown);
    let usage = lampas_query::adapter::direct3d::usage_text(&capture, 1, id(1)).unwrap();
    assert!(
        usage.contains("1 write copy-tiles-async #1 -> #2"),
        "{usage}"
    );
    assert!(
        usage.contains("2 read copy-tiles-async #1 -> #2"),
        "{usage}"
    );
    assert!(
        usage.contains("3 read-write copy-tiles-async #1 -> #2"),
        "{usage}"
    );
    assert!(usage.contains("4 write copy-tiles #1 -> #2@0"), "{usage}");
    assert!(usage.contains("5 read copy-tiles #1 -> #2@0"), "{usage}");
    assert!(
        usage.contains("6 read-write copy-tiles #1 -> #2@0"),
        "{usage}"
    );
}

#[test]
fn direct3d11_tile_copies_follow_their_direction_flags() {
    let scratch = Scratch::new("d3d11-direction");
    let buffer = || {
        md11::ResourceKind::Buffer(md11::BufferDesc {
            byte_width: 131072,
            usage: 0,
            bind_flags: 0,
            cpu_access_flags: 0,
            misc_flags: 0,
            structure_byte_stride: 0,
        })
    };
    let command = |flags: u32| md11::Command::CopyTiles {
        tiled_resource: id(1),
        tile_region_start: md11::TileCoordinate {
            x: 0,
            y: 0,
            z: 0,
            subresource: 0,
        },
        tile_region_size: md11::TileRegionSize {
            num_tiles: 2,
            use_box: false,
            width: 0,
            height: 0,
            depth: 0,
        },
        buffer: id(2),
        buffer_start_offset: 0,
        flags,
    };
    let records = vec![
        md11::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md11::Record::Device(md11::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md11::Record::Resource {
            id: id(1),
            resource: md11::ResourceDesc {
                kind: buffer(),
                initial: None,
            },
        },
        md11::Record::Resource {
            id: id(2),
            resource: md11::ResourceDesc {
                kind: buffer(),
                initial: None,
            },
        },
        md11::Record::FrameBegin(1),
        md11::Record::Commands {
            frame: 1,
            commands: vec![command(2), command(4), command(0)],
        },
        md11::Record::FrameEnd(1),
    ];
    let path = scratch.dir.join("tiles11.lcap");
    d3d11::write(&path, &records).unwrap();
    let capture = d3d11::Capture::load(&path, Verification::Complete).unwrap();
    let query = lampas_query::adapter::direct3d11::query_frame(&capture, 1);
    let accesses = |index: usize| -> Vec<(ObjectId, lampas_query::Access)> {
        query.events[index]
            .accesses
            .iter()
            .map(|access| (access.resource, access.access))
            .collect()
    };
    let write_tiled = vec![
        (id(2), lampas_query::Access::Read),
        (id(1), lampas_query::Access::Write),
    ];
    let write_linear = vec![
        (id(1), lampas_query::Access::Read),
        (id(2), lampas_query::Access::Write),
    ];
    let unknown = vec![
        (id(1), lampas_query::Access::ReadWrite),
        (id(2), lampas_query::Access::ReadWrite),
    ];
    assert_eq!(accesses(0), write_tiled);
    assert_eq!(accesses(1), write_linear);
    assert_eq!(accesses(2), unknown);
}
