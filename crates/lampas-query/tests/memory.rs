use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::file as d3d12_file;
use lampas_format::Verification;
use lampas_frame::Capture as VkCapture;
use lampas_metal::file as metal_file;
use lampas_model::direct3d as md12;
use lampas_model::metal as mdmetal;
use lampas_model::vulkan::{AccelerationStructure, Buffer, Image, Memory, MemoryBinding, Object};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-query-memory-{name}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn vk_buffer(size: u64, binding: MemoryBinding) -> Object {
    Object::Buffer(Buffer {
        size,
        usage: 0,
        usage_flags2: false,
        flags: 0,
        sharing_mode: 0,
        queue_families: Vec::new(),
        external_handle_types: 0,
        device_address_alignment: None,
        memory: binding,
        memory_group: None,
        video_profiles: Vec::new(),
    })
}

fn vk_image(extent: [u32; 3], format: u32, mip_levels: u32, binding: MemoryBinding) -> Object {
    Object::Image(Image {
        extent,
        format,
        external_format: None,
        external_properties: None,
        migration_format: None,
        migration_sampled: false,
        mip_levels,
        array_layers: 1,
        samples: 1,
        usage: 0,
        flags: 0,
        tiling: 1,
        image_type: 1,
        sharing_mode: 0,
        queue_families: Vec::new(),
        view_formats: Vec::new(),
        stencil_usage: None,
        external_handle_types: 0,
        downsample_factors: None,
        optical_flow_usage: None,
        tiling_control: None,
        compression: None,
        initial_layout: 0,
        memory: binding,
        memory_group: None,
        video_profiles: Vec::new(),
    })
}

#[test]
fn vulkan_memory_reports_allocations_aliasing_backed_and_estimated_images() {
    let mut capture = VkCapture::blank(GraphicsApi::Vulkan);
    capture.objects.insert(
        id(10),
        None,
        "main memory".to_owned(),
        Object::Memory(Memory {
            allocation_size: 4096,
            memory_type_index: 0,
            dedicated: None,
            external: None,
            device_address_alignment: None,
            allocation_flags: 0,
            device_mask: 0,
        }),
    );
    capture.objects.insert(
        id(20),
        None,
        "first".to_owned(),
        vk_buffer(
            256,
            MemoryBinding {
                memory: Some(id(10)),
                offset: 0,
                size: 512,
            },
        ),
    );
    capture.objects.insert(
        id(21),
        None,
        "second".to_owned(),
        vk_buffer(
            256,
            MemoryBinding {
                memory: Some(id(10)),
                offset: 256,
                size: 512,
            },
        ),
    );
    capture.objects.insert(
        id(22),
        None,
        "color".to_owned(),
        vk_image(
            [8, 8, 1],
            37,
            1,
            MemoryBinding {
                memory: Some(id(10)),
                offset: 768,
                size: 1024,
            },
        ),
    );
    capture.objects.insert(
        id(23),
        None,
        "rtas".to_owned(),
        Object::AccelerationStructure(AccelerationStructure {
            kind: 0,
            flags: 0,
            size: 128,
            device_address: 0,
            backing: Some(id(20)),
            backing_offset: 32,
            nv: None,
        }),
    );
    capture.objects.insert(
        id(24),
        None,
        "estimate".to_owned(),
        vk_image([8, 8, 1], 37, 2, MemoryBinding::default()),
    );
    let report = lampas_query::adapter::vulkan::memory_report(&capture, 0);
    assert_eq!(report.frame, 0);
    assert_eq!(report.totals.resources, 5);
    assert_eq!(report.totals.bytes, 2368);
    assert_eq!(report.totals.unknown, 0);
    assert_eq!(report.totals.backed, 1);
    assert_eq!(report.totals.backed_bytes, 128);
    assert_eq!(report.totals.allocations, 1);
    assert_eq!(report.totals.allocated_bytes, 4096);
    assert_eq!(report.totals.occupied_bytes, 1792);
    assert_eq!(report.totals.aliased_bytes, 256);
    assert_eq!(report.totals.unlocated, 0);

    let allocation = &report.allocations[0];
    assert_eq!(allocation.id, id(10));
    assert_eq!(allocation.kind, "memory");
    assert_eq!(allocation.name, "main memory");
    assert_eq!(allocation.bytes, 4096);
    assert_eq!(
        allocation.fields,
        vec![("memoryType".to_owned(), "0".to_owned())]
    );
    assert_eq!(allocation.placed, 3);
    assert_eq!(allocation.assigned_bytes, 2048);
    assert_eq!(allocation.occupied_bytes, 1792);
    assert_eq!(allocation.aliased_bytes, 256);

    let by_id = |raw: u32| {
        report
            .resources
            .iter()
            .find(|resource| resource.id == id(raw))
            .unwrap()
    };
    let first = by_id(20);
    assert_eq!(first.kind, "buffer");
    assert_eq!(first.bytes, Some(512));
    assert_eq!(
        first.placement,
        lampas_query::MemoryPlacement::Allocated {
            heap: id(10),
            offset: Some(0),
        }
    );
    let color = by_id(22);
    assert_eq!(color.kind, "texture");
    assert_eq!(color.bytes, Some(1024));
    assert_eq!(color.format.as_deref(), Some("R8G8B8A8_UNORM"));
    assert_eq!(color.extent, Some([8, 8, 1]));
    let structure = by_id(23);
    assert_eq!(structure.kind, "acceleration-structure");
    assert_eq!(structure.bytes, Some(128));
    assert_eq!(
        structure.placement,
        lampas_query::MemoryPlacement::Backed {
            resource: id(20),
            offset: 32,
        }
    );
    let estimate = by_id(24);
    assert_eq!(estimate.bytes, Some(320));
    assert_eq!(estimate.placement, lampas_query::MemoryPlacement::Unbound);

    let text = report.text();
    assert!(
        text.starts_with("memory frame=0 resources=5 bytes=2.3KiB"),
        "{text}"
    );
    assert!(
        text.contains(
            "allocation 10 kind=memory name=\"main memory\" bytes=4KiB memoryType=0 placed=3 assigned=2KiB occupied=1.8KiB aliased=256B"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "resource 24 kind=texture name=estimate bytes=320B format=R8G8B8A8_UNORM extent=8x8x1 placement=unbound"
        ),
        "{text}"
    );
    assert!(
        text.contains("resource 23 kind=acceleration-structure name=rtas bytes=128B placement=backed backing=20 offset=32"),
        "{text}"
    );

    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["totals"]["resources"], 5);
    assert_eq!(json["totals"]["aliased_bytes"], 256);
    assert_eq!(json["resources"][0]["id"], 20);
    assert_eq!(json["resources"][0]["placement"], "allocated");
    assert_eq!(json["resources"][0]["heap"], 10);
    assert_eq!(json["resources"][0]["offset"], 0);
    assert_eq!(json["resources"][3]["placement"], "backed");
    assert_eq!(json["resources"][3]["backing"], 20);
    assert_eq!(json["resources"][3]["offset"], 32);
    assert_eq!(json["allocations"][0]["fields"]["memoryType"], "0");

    let limited = report.limited(2);
    assert_eq!(limited.totals, report.totals);
    assert_eq!(limited.resources.len(), 2);
    assert_eq!(limited.resources[0].id, id(22));
    assert_eq!(limited.resources[1].id, id(20));
    assert_eq!(limited.allocations.len(), 1);
}

fn d3d12_heap() -> md12::HeapDesc {
    md12::HeapDesc {
        size: 4096,
        heap_type: 1,
        cpu_page_property: 0,
        memory_pool: 0,
        creation_node_mask: 1,
        visible_node_mask: 1,
        alignment: 0,
        flags: 0,
    }
}

fn d3d12_texture(width: u64, height: u32, format: u32) -> md12::TextureDesc {
    md12::TextureDesc {
        dimension: md12::TextureDimension::Texture2D,
        width,
        height,
        depth_or_array_size: 1,
        mip_levels: 1,
        format,
        sample_count: 1,
        sample_quality: 0,
        layout: 0,
        layout_guid: None,
        sampler_feedback_mip_region: [0, 0, 0],
    }
}

fn d3d12_descriptor(
    name: &str,
    kind: md12::ResourceKind,
    placement: md12::ResourcePlacement,
) -> md12::ResourceDesc {
    md12::ResourceDesc {
        name: name.to_owned(),
        heap: md12::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags: 0,
        initial_state: 0,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind,
        placement,
    }
}

#[test]
fn direct3d12_memory_reports_heaps_placement_aliasing_and_committed_textures() {
    let scratch = Scratch::new("d3d12");
    let path = scratch.0.join("capture.lcap");
    let records = vec![
        md12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md12::Record::CaptureInfo(md12::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md12::Record::Device(md12::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md12::Record::Heap {
            id: id(7),
            heap: d3d12_heap(),
        },
        md12::Record::Resource {
            id: id(1),
            created: 1,
            resource: d3d12_descriptor(
                "first",
                md12::ResourceKind::Buffer { size: 128 },
                md12::ResourcePlacement::Placed {
                    heap: id(7),
                    offset: 0,
                },
            ),
        },
        md12::Record::Resource {
            id: id(2),
            created: 1,
            resource: d3d12_descriptor(
                "second",
                md12::ResourceKind::Buffer { size: 128 },
                md12::ResourcePlacement::Placed {
                    heap: id(7),
                    offset: 64,
                },
            ),
        },
        md12::Record::Resource {
            id: id(3),
            created: 1,
            resource: d3d12_descriptor(
                "rt",
                md12::ResourceKind::Texture(d3d12_texture(4, 4, 28)),
                md12::ResourcePlacement::Committed,
            ),
        },
        md12::Record::Resource {
            id: id(4),
            created: 1,
            resource: d3d12_descriptor(
                "sparse",
                md12::ResourceKind::Buffer { size: 256 },
                md12::ResourcePlacement::Reserved,
            ),
        },
        md12::Record::Resource {
            id: id(5),
            created: 1,
            resource: d3d12_descriptor(
                "placed texture",
                md12::ResourceKind::Texture(d3d12_texture(4, 4, 28)),
                md12::ResourcePlacement::Placed {
                    heap: id(7),
                    offset: 192,
                },
            ),
        },
        md12::Record::Queue {
            id: id(20),
            queue: md12::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md12::Record::FrameBegin(1),
        md12::Record::Submission {
            frame: 1,
            submission: md12::Submission::Execute {
                queue: id(20),
                commands: Vec::new(),
            },
        },
        md12::Record::FrameEnd(1),
    ];
    d3d12_file::write(&path, &records).unwrap();
    let capture = d3d12_file::Capture::load(&path, Verification::Complete).unwrap();
    let report = lampas_query::adapter::direct3d::memory_report(&capture, 1);
    assert_eq!(report.frame, 1);
    assert_eq!(report.totals.resources, 5);
    assert_eq!(report.totals.bytes, 640);
    assert_eq!(report.totals.allocations, 1);
    assert_eq!(report.totals.allocated_bytes, 4096);
    assert_eq!(report.totals.occupied_bytes, 256);
    assert_eq!(report.totals.aliased_bytes, 64);

    let allocation = &report.allocations[0];
    assert_eq!(allocation.id, id(7));
    assert_eq!(allocation.kind, "heap");
    assert_eq!(allocation.bytes, 4096);
    assert_eq!(allocation.placed, 3);
    assert_eq!(allocation.assigned_bytes, 320);
    assert_eq!(allocation.occupied_bytes, 256);
    assert_eq!(allocation.aliased_bytes, 64);
    assert_eq!(
        allocation.fields,
        vec![
            ("heapType".to_owned(), "default".to_owned()),
            ("flags".to_owned(), "0x0".to_owned()),
        ]
    );

    let by_id = |raw: u32| {
        report
            .resources
            .iter()
            .find(|resource| resource.id == id(raw))
            .unwrap()
    };
    assert_eq!(
        by_id(1).placement,
        lampas_query::MemoryPlacement::Allocated {
            heap: id(7),
            offset: Some(0),
        }
    );
    assert_eq!(by_id(3).bytes, Some(64));
    assert_eq!(by_id(3).format.as_deref(), Some("R8G8B8A8_UNORM"));
    assert_eq!(by_id(3).extent, Some([4, 4, 1]));
    assert_eq!(by_id(3).placement, lampas_query::MemoryPlacement::Committed);
    assert_eq!(by_id(4).bytes, Some(256));
    assert_eq!(by_id(4).placement, lampas_query::MemoryPlacement::Reserved);
    assert_eq!(by_id(5).bytes, Some(64));
    assert_eq!(by_id(5).kind, "texture");
    assert_eq!(
        by_id(5).placement,
        lampas_query::MemoryPlacement::Allocated {
            heap: id(7),
            offset: Some(192),
        }
    );
    let text = report.text();
    assert!(
        text.contains("memory frame=1 resources=5 bytes=640B"),
        "{text}"
    );
    assert!(
        text.contains(
            "allocation 7 kind=heap name=- bytes=4KiB heapType=default flags=0x0 placed=3"
        ),
        "{text}"
    );
    assert!(text.contains("resource 5 kind=texture name=\"placed texture\" bytes=64B format=R8G8B8A8_UNORM extent=4x4x1 placement=allocated heap=7 offset=192"), "{text}");
}

#[test]
fn metal_memory_reports_heap_placements_unlocated_and_backed_tensors() {
    let scratch = Scratch::new("metal");
    let path = scratch.0.join("capture.lcap");
    let texture = mdmetal::TextureDesc {
        texture_type: lampas_metal::layout::TEXTURE_TYPE_2D,
        pixel_format: 70,
        width: 4,
        height: 4,
        depth: 1,
        mipmap_level_count: 1,
        sample_count: 1,
        array_length: 1,
        usage: 0,
        options: 0,
    };
    let records = vec![
        mdmetal::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        mdmetal::Record::Device(mdmetal::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        mdmetal::Record::Resource {
            id: id(9),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "heap".to_owned(),
                kind: mdmetal::ResourceKind::Heap(mdmetal::HeapDesc {
                    size: 1024,
                    resource_options: 0,
                    heap_type: 1,
                    sparse_page_size: 0,
                    max_compatible_placement_sparse_page_size: 0,
                }),
            },
        },
        mdmetal::Record::Resource {
            id: id(1),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "first".to_owned(),
                kind: mdmetal::ResourceKind::Buffer(mdmetal::BufferDesc {
                    length: 256,
                    options: 0,
                }),
            },
        },
        mdmetal::Record::HeapPlacement {
            resource: id(1),
            heap: id(9),
            offset: Some(0),
        },
        mdmetal::Record::Resource {
            id: id(2),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "second".to_owned(),
                kind: mdmetal::ResourceKind::Buffer(mdmetal::BufferDesc {
                    length: 256,
                    options: 0,
                }),
            },
        },
        mdmetal::Record::HeapPlacement {
            resource: id(2),
            heap: id(9),
            offset: Some(128),
        },
        mdmetal::Record::Resource {
            id: id(3),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "rt".to_owned(),
                kind: mdmetal::ResourceKind::Texture(texture),
            },
        },
        mdmetal::Record::Resource {
            id: id(4),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "tensor".to_owned(),
                kind: mdmetal::ResourceKind::Tensor(mdmetal::TensorDesc {
                    dimensions: vec![4, 4],
                    strides: None,
                    data_type: mdmetal::TENSOR_DATA_TYPE_FLOAT16,
                    usage: mdmetal::TENSOR_USAGE_COMPUTE,
                    resource_options: 0,
                    buffer: Some(mdmetal::TensorBuffer {
                        buffer: id(1),
                        offset: 32,
                    }),
                }),
            },
        },
        mdmetal::Record::Resource {
            id: id(5),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "unlocated".to_owned(),
                kind: mdmetal::ResourceKind::Buffer(mdmetal::BufferDesc {
                    length: 64,
                    options: 0,
                }),
            },
        },
        mdmetal::Record::HeapPlacement {
            resource: id(5),
            heap: id(9),
            offset: None,
        },
        mdmetal::Record::FrameBegin(1),
        mdmetal::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        mdmetal::Record::FrameEnd(1),
    ];
    metal_file::write(&path, &records).unwrap();
    let capture = metal_file::Capture::load(&path, Verification::Complete).unwrap();
    let report = lampas_query::adapter::metal::memory_report(&capture, 1);
    assert_eq!(report.totals.resources, 5);
    assert_eq!(report.totals.bytes, 640);
    assert_eq!(report.totals.backed, 1);
    assert_eq!(report.totals.backed_bytes, 32);
    assert_eq!(report.totals.allocations, 1);
    assert_eq!(report.totals.allocated_bytes, 1024);
    assert_eq!(report.totals.occupied_bytes, 384);
    assert_eq!(report.totals.aliased_bytes, 128);
    assert_eq!(report.totals.unlocated, 1);
    assert_eq!(report.totals.unlocated_bytes, 64);

    let allocation = &report.allocations[0];
    assert_eq!(allocation.id, id(9));
    assert_eq!(allocation.name, "heap");
    assert_eq!(allocation.placed, 3);
    assert_eq!(allocation.assigned_bytes, 576);
    assert_eq!(allocation.occupied_bytes, 384);
    assert_eq!(allocation.aliased_bytes, 128);
    assert_eq!(allocation.unlocated, 1);
    assert_eq!(allocation.unlocated_bytes, 64);
    assert_eq!(
        allocation.fields,
        vec![
            ("heapType".to_owned(), "placement".to_owned()),
            ("options".to_owned(), "0x0".to_owned()),
        ]
    );

    let by_id = |raw: u32| {
        report
            .resources
            .iter()
            .find(|resource| resource.id == id(raw))
            .unwrap()
    };
    assert_eq!(
        by_id(1).placement,
        lampas_query::MemoryPlacement::Allocated {
            heap: id(9),
            offset: Some(0),
        }
    );
    assert_eq!(by_id(3).bytes, Some(64));
    assert_eq!(by_id(3).format.as_deref(), Some("R8G8B8A8_UNORM"));
    assert_eq!(by_id(3).extent, Some([4, 4, 1]));
    assert_eq!(by_id(3).placement, lampas_query::MemoryPlacement::Committed);
    let tensor = by_id(4);
    assert_eq!(tensor.kind, "tensor");
    assert_eq!(tensor.bytes, Some(32));
    assert_eq!(
        tensor.placement,
        lampas_query::MemoryPlacement::Backed {
            resource: id(1),
            offset: 32,
        }
    );
    assert_eq!(
        by_id(5).placement,
        lampas_query::MemoryPlacement::Allocated {
            heap: id(9),
            offset: None,
        }
    );
    let text = report.text();
    assert!(text.contains("unlocated=1 unlocated_bytes=64B"), "{text}");
    assert!(
        text.contains(
            "resource 5 kind=buffer name=unlocated bytes=64B placement=allocated heap=9\n"
        ),
        "{text}"
    );
}
