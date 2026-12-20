use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::ObjectId;
use lampas_direct3d::d3d11;
use lampas_direct3d::layout::msaa_layout11;
use lampas_format::Verification;
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-direct3d11-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

struct Reply {
    text: String,
    code: i32,
}

fn run_lines(lines: &[String]) -> Vec<Reply> {
    let mut input = lines.join("\n");
    input.push('\n');
    let mut output = Vec::new();
    run_session(Cursor::new(input.into_bytes()), &mut output, false).unwrap();
    let text = String::from_utf8(output).unwrap();
    let prefix = format!("{END_SENTINEL} ");
    let mut replies = Vec::new();
    let mut current = String::new();
    for line in text.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix(&prefix) {
            let code = rest.trim().parse().unwrap();
            replies.push(Reply {
                text: std::mem::take(&mut current),
                code,
            });
        } else {
            current.push_str(line);
        }
    }
    replies
}

fn run_command(line: String) -> Reply {
    let mut replies = run_lines(&[line]);
    assert_eq!(replies.len(), 1);
    replies.remove(0)
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn write_capture(path: &Path) -> Vec<u8> {
    let msaa = md::Texture2DDesc {
        width: 4,
        height: 4,
        mip_levels: 1,
        array_size: 1,
        format: 28,
        sample_count: 4,
        sample_quality: 0,
        usage: 0,
        bind_flags: 32,
        cpu_access_flags: 0,
        misc_flags: 0,

        layout: 0,
    };
    let layout = msaa_layout11(&msaa).unwrap();
    assert_eq!(layout.total_bytes, 256);
    let mut msaa_data = Vec::with_capacity(256);
    for sample in 0..4u8 {
        for _ in 0..16 {
            msaa_data.extend_from_slice(&[sample + 1, 0x10 * (sample + 1), 0x20, 0xff]);
        }
    }
    let mut texture3d = Vec::with_capacity(32);
    for value in 0..32u8 {
        texture3d.push(value);
    }
    let texture1d = vec![1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
    let mut records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xb000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture3D(md::Texture3DDesc {
                    width: 2,
                    height: 2,
                    depth: 2,
                    mip_levels: 1,
                    format: 28,
                    usage: 0,
                    bind_flags: 8,
                    cpu_access_flags: 0,
                    misc_flags: 0,

                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(msaa),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(3),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture1D(md::Texture1DDesc {
                    width: 4,
                    mip_levels: 1,
                    array_size: 1,
                    format: 28,
                    usage: 0,
                    bind_flags: 8,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(4),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 16,
                    usage: 0,
                    bind_flags: 16,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::ObjectNamed {
            id: id(1),
            name: "volume".to_owned(),
        },
        md::Record::View {
            id: id(5),
            view: md::View {
                resource: id(2),
                kind: md::ViewKind::RenderTarget,
                desc: md::ViewDesc {
                    format: 28,
                    dimension: 6,
                    ..Default::default()
                },
            },
        },
        md::Record::Query {
            id: id(10),
            desc: md::QueryDesc {
                query: 1,
                misc_flags: 0,
                context_type: 0,
            },
            predicate: false,
        },
        md::Record::CommandList {
            id: id(11),
            list: md::CommandList {
                origin: 9,
                restore_state: true,
                commands: vec![md::Command::ClearState],
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SetConstantBufferRanges {
                    stage: md::ShaderStage::Geometry,
                    start_slot: 0,
                    buffers: vec![Some(id(4))],
                    first_constants: vec![2],
                    num_constants: vec![16],
                },
                md::Command::SetStreamOutputTargets {
                    targets: vec![Some(md::StreamOutputTarget {
                        buffer: id(4),
                        offset: 4,
                    })],
                },
                md::Command::BeginQuery(id(10)),
                md::Command::DrawInstancedIndirect {
                    buffer: id(4),
                    offset: 0,
                },
                md::Command::EndQuery(id(10)),
                md::Command::SetPredication {
                    predicate: Some(id(10)),
                    value: true,
                },
                md::Command::DrawIndexedInstancedIndirect {
                    buffer: id(4),
                    offset: 2,
                },
                md::Command::DispatchIndirect {
                    buffer: id(4),
                    offset: 4,
                },
                md::Command::DrawAuto,
                md::Command::CopyStructureCount {
                    destination: id(4),
                    destination_offset: 8,
                    source: id(5),
                },
                md::Command::CopySubresourceRegion1 {
                    destination: id(1),
                    destination_subresource: 0,
                    destination_x: 1,
                    destination_y: 0,
                    destination_z: 0,
                    source: id(1),
                    source_subresource: 0,
                    source_box: None,
                    copy_flags: 1,
                },
                md::Command::UpdateSubresource1 {
                    destination: id(1),
                    destination_subresource: 0,
                    destination_box: None,
                    data: vec![1, 2, 3, 4],
                    copy_flags: 2,
                },
                md::Command::ClearView {
                    view: id(5),
                    color: [0.5, 0.25, 0.125, 1.0],
                    rects: vec![lampas_model::direct3d::Rect {
                        left: 0,
                        top: 0,
                        right: 2,
                        bottom: 2,
                    }],
                },
                md::Command::DiscardResource(id(4)),
                md::Command::DiscardView {
                    view: id(5),
                    rects: Vec::new(),
                },
                md::Command::SetResourceMinLOD {
                    resource: id(3),
                    min_lod: 1.0,
                },
                md::Command::ExecuteCommandList {
                    list: id(11),
                    restore_state: true,
                },
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::CallStack {
            id: 1,
            stack: lampas_core::CallStack {
                frames: vec![lampas_core::StackFrame {
                    module: "d3d11-app.exe".to_owned(),
                    offset: 0x1200,
                }],
            },
        },
        md::Record::CallStack {
            id: 2,
            stack: lampas_core::CallStack {
                frames: vec![lampas_core::StackFrame {
                    module: "renderer.dll".to_owned(),
                    offset: 0x3400,
                }],
            },
        },
        md::Record::ResourceStack {
            resource: id(1),
            stack: 2,
        },
        md::Record::EventStacks {
            frame: 1,
            first: 1,
            stacks: vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            data: texture3d,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: msaa_data.clone(),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(3),
            data: texture1d.clone(),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(4),
            data: vec![7; 16],
        },
    ];
    records.push(md::Record::Fault(lampas_model::direct3d::D3dFaultReport {
        frame: Some(1),
        operation: "GetDeviceRemovedReason".to_owned(),
        reason: 0x887A_0006_u32 as i32,
        device_state: 3,
        breadcrumbs: Vec::new(),
        page_fault: None,
        debug_messages: Vec::new(),
        event: None,
        call_stack: lampas_core::CallStack::default(),
    }));
    d3d11::write(path, &records).unwrap();
    msaa_data
}

#[test]
fn direct3d11_inspects_dimensions_queries_lists_and_extended_commands() {
    let dir = TempDir::new("inspect");
    let capture = dir.path().join("capture.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let summary = run_command(format!("summary {quoted_capture}"));
    assert_eq!(summary.code, 0, "{}", summary.text);
    assert!(summary.text.contains("queries 1"), "{}", summary.text);
    assert!(summary.text.contains("commandLists 1"), "{}", summary.text);
    let resources = run_command(format!("resources {quoted_capture}"));
    assert_eq!(resources.code, 0, "{}", resources.text);
    assert!(
        resources
            .text
            .contains("resource 1 kind texture3d extent 2x2x2")
            && resources.text.contains("name volume"),
        "{}",
        resources.text
    );
    assert!(
        resources
            .text
            .contains("resource 3 kind texture1d extent 4 array 1"),
        "{}",
        resources.text
    );
    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    for expected in [
        "event 1 gs-constant-buffer-ranges slot 0 count 1",
        "event 2 stream-output-targets #4 count 1",
        "event 3 begin-query #10",
        "event 4 draw-instanced-indirect #4@0",
        "event 5 end-query #10",
        "event 6 predication #10 value true",
        "event 7 draw-indexed-instanced-indirect #4@2",
        "event 8 dispatch-indirect #4@4",
        "event 9 draw-auto",
        "event 10 copy-structure-count #4@8 <- #5",
        "event 11 copy-subresource1 #1#0@1,0,0 -> #1#0 box full flags 0x1",
        "event 12 update-subresource1 #1#0 bytes 4 box full flags 0x2",
        "event 13 clear-view #5 color 0.5 0.25 0.12 1 rects 1",
        "event 14 discard-resource #4",
        "event 15 discard-view #5 rects 0",
        "event 16 resource-min-lod #3 1",
        "event 17 execute-command-list #11 restore true",
        "events 17",
    ] {
        assert!(
            events.text.contains(expected),
            "missing {expected:?} in {}",
            events.text
        );
    }
    let draws = run_command(format!("events {quoted_capture} --draws"));
    assert_eq!(draws.code, 0, "{}", draws.text);
    for expected in [
        "draw-instanced-indirect",
        "draw-indexed-instanced-indirect",
        "dispatch-indirect",
        "draw-auto",
        "events 4",
    ] {
        assert!(
            draws.text.contains(expected),
            "missing {expected:?} in {}",
            draws.text
        );
    }
    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    assert!(validate.text.contains("queries 1"), "{}", validate.text);
    assert!(
        validate.text.contains("commandLists 1"),
        "{}",
        validate.text
    );
}

#[test]
fn direct3d11_exports_one_three_dimensional_and_multisample_content() {
    let dir = TempDir::new("content");
    let capture = dir.path().join("capture.lcap");
    let msaa_data = write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let texture1d = dir.path().join("texture1d.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --out {}",
        quoted(&texture1d)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("16B texture1d"), "{}", reply.text);
    assert_eq!(
        std::fs::read(&texture1d).unwrap(),
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
    );
    let texture3d = dir.path().join("texture3d.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --out {}",
        quoted(&texture3d)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("32B texture3d"), "{}", reply.text);
    assert_eq!(std::fs::read(&texture3d).unwrap().len(), 32);
    let slice = dir.path().join("texture3d-slice.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --slice 1 --out {}",
        quoted(&slice)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert_eq!(
        std::fs::read(&slice).unwrap(),
        (16u8..32).collect::<Vec<_>>()
    );
    let sample = dir.path().join("sample.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 2 --sample 1 --out {}",
        quoted(&sample)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("64B texture2d"), "{}", reply.text);
    assert_eq!(std::fs::read(&sample).unwrap(), msaa_data[64..128]);
    let stencil = dir.path().join("sample-stencil.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 2 --sample 2 --aspect color --out {}",
        quoted(&stencil)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert_eq!(std::fs::read(&stencil).unwrap(), msaa_data[128..192]);
    let missing = dir.path().join("missing.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 2 --sample 9 --out {}",
        quoted(&missing)
    ));
    assert_eq!(reply.code, 1, "{}", reply.text);
    let directory = dir.path().join("all");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 2 --dir {}",
        quoted(&directory)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("files=4 size=256B"), "{}", reply.text);
    assert!(
        directory
            .join("2-mip0-layer0-sample0-plane0-color.raw")
            .is_file()
    );
    let stats = run_command(format!("stats {quoted_capture} --resource 3"));
    assert_eq!(stats.code, 0, "{}", stats.text);
    for expected in [
        "resource 3 texture1d - stage=end format=VK_FORMAT_R8G8B8A8_UNORM aspect=color extent=4x1x1 mip=0 layer=0 sample=0",
        "pixels=4 nonzeroPixels=4 bounds=0,0,0..3,0,0",
        "channel r min=0.003922 max=0.05098 mean=0.027451 nonzero=4 nan=0 posInf=0 negInf=0",
        "channel a min=0.015686 max=0.062745 mean=0.039216 nonzero=4 nan=0 posInf=0 negInf=0",
    ] {
        assert!(
            stats.text.contains(expected),
            "missing {expected:?} in {}",
            stats.text
        );
    }
    let stats = run_command(format!("stats {quoted_capture} --resource 4"));
    assert_eq!(stats.code, 0, "{}", stats.text);
    assert_eq!(
        stats.text,
        "resource 4 buffer - stage=end bytes=16B\nmin=7 max=7 mean=7 nonzero=16 distinct=1\n"
    );
    let slice_stats = run_command(format!("stats {quoted_capture} --resource 1 --slice 1"));
    assert_eq!(slice_stats.code, 0, "{}", slice_stats.text);
    assert!(slice_stats.text.contains("extent=2x2x1"));
    assert!(
        slice_stats
            .text
            .contains("pixels=4 nonzeroPixels=4 bounds=0,0,0..1,1,0")
    );
    let dds_out = dir.path().join("texture1d.dds");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --out {}",
        quoted(&dds_out)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("dds"), "{}", reply.text);
    let bytes = std::fs::read(&dds_out).unwrap();
    assert_eq!(bytes.len(), 148 + 16);
    assert_eq!(&bytes[..4], b"DDS ");
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 4);
    assert_eq!(bytes[148..], (1..=16_u8).collect::<Vec<_>>()[..]);
    let volume_dds = dir.path().join("texture3d.dds");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --out {}",
        quoted(&volume_dds)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    let bytes = std::fs::read(&volume_dds).unwrap();
    assert_eq!(bytes.len(), 148 + 32);
    assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(bytes[132..136].try_into().unwrap()), 4);
    assert_eq!(bytes[148..], (0..32_u8).collect::<Vec<_>>()[..]);
}

#[test]
fn direct3d11_exports_multiplanar_planes_and_recombines_rgb() {
    let dir = TempDir::new("planar");
    let capture = dir.path().join("nv12.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xb000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 2,
                    height: 2,
                    mip_levels: 1,
                    array_size: 1,
                    format: 103,
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 0x20,
                    cpu_access_flags: 0,
                    misc_flags: 0,

                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            data: vec![16, 16, 235, 235, 128, 128],
        },
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let recombined = dir.path().join("rgb.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --aspect planes --out {}",
        quoted(&recombined)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("16B texture2d"), "{}", reply.text);
    let pixels = std::fs::read(&recombined).unwrap();
    assert_eq!(pixels.len(), 16);
    assert!(pixels[..3].iter().all(|value| *value <= 2), "{pixels:?}");
    assert_eq!(pixels[3], 255);
    assert!(
        pixels[8..11].iter().all(|value| *value >= 253),
        "{pixels:?}"
    );
    assert_eq!(pixels[11], 255);
    let luma = dir.path().join("luma.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --aspect plane0 --out {}",
        quoted(&luma)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert_eq!(std::fs::read(&luma).unwrap(), vec![16, 16, 235, 235]);
    let chroma = dir.path().join("chroma.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --aspect plane1 --out {}",
        quoted(&chroma)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert_eq!(std::fs::read(&chroma).unwrap(), vec![128, 128]);
    let default = dir.path().join("default.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --out {}",
        quoted(&default)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert_eq!(std::fs::read(&default).unwrap(), vec![16, 16, 235, 235]);
    let directory = dir.path().join("all");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --dir {}",
        quoted(&directory)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("files=2"), "{}", reply.text);
    assert!(directory.join("1-mip0-layer0-plane0-plane 0.raw").is_file());
    assert!(directory.join("1-mip0-layer0-plane1-plane 1.raw").is_file());
    let png = dir.path().join("rgb.png");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --aspect planes --out {}",
        quoted(&png)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(
        std::fs::read(&png)
            .unwrap()
            .starts_with(&[0x89, b'P', b'N', b'G'])
    );
}

#[test]
fn direct3d11_recombined_exports_handle_p010_layers_directories_and_nonplanar_validation() {
    let dir = TempDir::new("planar-paths");
    let capture = dir.path().join("p010.lcap");
    let black = 64_u16 << 6;
    let white = 940_u16 << 6;
    let neutral = 512_u16 << 6;
    let mut content = Vec::new();
    for _ in 0..4 {
        content.extend_from_slice(&black.to_le_bytes());
    }
    for _ in 0..4 {
        content.extend_from_slice(&white.to_le_bytes());
    }
    for _ in 0..4 {
        content.extend_from_slice(&neutral.to_le_bytes());
    }
    assert_eq!(content.len(), 24);
    let texture = |format: u32, array_size: u32| md::Texture2DDesc {
        width: 2,
        height: 2,
        mip_levels: 1,
        array_size,
        format,
        sample_count: 1,
        sample_quality: 0,
        usage: 0,
        bind_flags: 0x20,
        cpu_access_flags: 0,
        misc_flags: 0,
        layout: 0,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xb000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(texture(104, 2)),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(3),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(texture(28, 1)),
                initial: None,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            data: content,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(3),
            data: vec![1; 16],
        },
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let black_pixels = [0_u8, 0, 0, 255].repeat(4);
    let white_pixels = [255_u8; 4].repeat(4);
    let layer0 = dir.path().join("layer0.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --layer 0 --aspect planes --out {}",
        quoted(&layer0)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert_eq!(std::fs::read(&layer0).unwrap(), black_pixels);
    let layer1 = dir.path().join("layer1.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --layer 1 --aspect planes --out {}",
        quoted(&layer1)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert_eq!(std::fs::read(&layer1).unwrap(), white_pixels);
    let directory = dir.path().join("recombined");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 1 --dir {} --aspect planes",
        quoted(&directory)
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("files=2"), "{}", reply.text);
    assert_eq!(
        std::fs::read(directory.join("1-mip0-layer0-planes.rgba.raw")).unwrap(),
        black_pixels
    );
    assert_eq!(
        std::fs::read(directory.join("1-mip0-layer1-planes.rgba.raw")).unwrap(),
        white_pixels
    );
    let bad = dir.path().join("bad.raw");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --aspect planes --out {}",
        quoted(&bad)
    ));
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(reply.text.contains("has no plane aspect"), "{}", reply.text);
    let bad_directory = dir.path().join("bad-dir");
    let reply = run_command(format!(
        "content {quoted_capture} --resource 3 --dir {} --aspect planes",
        quoted(&bad_directory)
    ));
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(reply.text.contains("has no plane aspect"), "{}", reply.text);
}

#[test]
fn direct3d11_reports_context_state_fence_tiled_and_annotation_commands() {
    let dir = TempDir::new("extended");
    let capture = dir.path().join("capture.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xb000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 65536,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0x20000,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 4,
                    height: 4,
                    mip_levels: 1,
                    array_size: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 8,
                    cpu_access_flags: 0,
                    misc_flags: 0x40000,

                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::Counter {
            id: id(3),
            desc: md::CounterDesc {
                counter: 0x40000000,
                misc_flags: 0,
            },
        },
        md::Record::ContextState {
            id: id(4),
            desc: md::ContextStateDesc {
                flags: 0,
                feature_levels: vec![0xb000],
                sdk_version: 7,
                emulated_interface: Some([1; 16]),
                chosen_feature_level: 0xb000,
            },
        },
        md::Record::Fence {
            id: id(5),
            desc: md::FenceDesc {
                initial_value: 0,
                flags: 0,
                shared: false,
            },
        },
        md::Record::TileOperation {
            frame: 0,
            operation: md::TileOperation::Update(md::TileMappingUpdate {
                resource: id(2),
                regions: vec![md::TileMappingRegion {
                    start: md::TileCoordinate {
                        x: 0,
                        y: 0,
                        z: 0,
                        subresource: 0,
                    },
                    size: md::TileRegionSize {
                        num_tiles: 1,
                        use_box: false,
                        width: 0,
                        height: 0,
                        depth: 0,
                    },
                }],
                tile_pool: Some(id(1)),
                ranges: vec![md::TileMappingRange {
                    flags: 0,
                    tile_pool_start_offset: 0,
                    tile_count: 1,
                }],
                flags: 0,
            }),
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SwapDeviceContextState {
                    state: id(4),
                    previous: None,
                },
                md::Command::SignalFence {
                    fence: id(5),
                    value: 2,
                },
                md::Command::WaitFence {
                    fence: id(5),
                    value: 1,
                },
                md::Command::Flush1 { context_type: 2 },
                md::Command::SetHardwareProtectionState { enabled: false },
                md::Command::UpdateTileMappings {
                    update: md::TileMappingUpdate {
                        resource: id(2),
                        regions: Vec::new(),
                        tile_pool: Some(id(1)),
                        ranges: Vec::new(),
                        flags: 0,
                    },
                },
                md::Command::CopyTileMappings {
                    copy: md::TileMappingCopy {
                        destination: id(2),
                        destination_coordinate: md::TileCoordinate {
                            x: 0,
                            y: 0,
                            z: 0,
                            subresource: 0,
                        },
                        source: id(2),
                        source_coordinate: md::TileCoordinate {
                            x: 0,
                            y: 0,
                            z: 0,
                            subresource: 0,
                        },
                        region_size: md::TileRegionSize {
                            num_tiles: 1,
                            use_box: false,
                            width: 0,
                            height: 0,
                            depth: 0,
                        },
                        flags: 0,
                    },
                },
                md::Command::CopyTiles {
                    tiled_resource: id(2),
                    tile_region_start: md::TileCoordinate {
                        x: 0,
                        y: 0,
                        z: 0,
                        subresource: 0,
                    },
                    tile_region_size: md::TileRegionSize {
                        num_tiles: 1,
                        use_box: false,
                        width: 0,
                        height: 0,
                        depth: 0,
                    },
                    buffer: id(1),
                    buffer_start_offset: 0,
                    flags: 2,
                },
                md::Command::UpdateTiles {
                    destination: id(2),
                    tile_region_start: md::TileCoordinate {
                        x: 0,
                        y: 0,
                        z: 0,
                        subresource: 0,
                    },
                    tile_region_size: md::TileRegionSize {
                        num_tiles: 1,
                        use_box: false,
                        width: 0,
                        height: 0,
                        depth: 0,
                    },
                    data: vec![1; 8],
                    flags: 1,
                },
                md::Command::ResizeTilePool {
                    tile_pool: id(1),
                    new_size: 131072,
                },
                md::Command::TiledResourceBarrier {
                    before: Some(id(2)),
                    after: None,
                },
                md::Command::BeginEvent {
                    label: "pass".to_owned(),
                    data: 1,
                },
                md::Command::SetMarker {
                    label: "point".to_owned(),
                    data: 2,
                },
                md::Command::EndEvent,
                md::Command::WriteSubresource {
                    resource: id(2),
                    subresource: 0,
                    destination_box: None,
                    data: vec![3; 8],
                },
                md::Command::AcquireKeyedMutex {
                    resource: id(2),
                    key: 4,
                    milliseconds: 10,
                },
                md::Command::ReleaseKeyedMutex {
                    resource: id(2),
                    key: 5,
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let summary = run_command(format!("summary {quoted_capture}"));
    assert_eq!(summary.code, 0, "{}", summary.text);
    for expected in [
        "counters 1",
        "contextStates 1",
        "fences 1",
        "tileOperations 1",
    ] {
        assert!(summary.text.contains(expected), "{}", summary.text);
    }
    let resources = run_command(format!("resources {quoted_capture}"));
    assert_eq!(resources.code, 0, "{}", resources.text);
    for expected in [
        "resource 1 kind buffer size 64KiB usage 0 bind 0x0 misc 0x20000",
        "resource 2 kind texture2d extent 4x4 array 1 mips 1 format 0x1c usage 0 bind 0x8 misc 0x40000",
    ] {
        assert!(
            resources.text.contains(expected),
            "missing {expected:?} in {}",
            resources.text
        );
    }
    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    for expected in [
        "swap-context-state #4",
        "signal-fence #5 2",
        "wait-fence #5 1",
        "flush1 2",
        "hardware-protection false",
        "tile-mappings resource #2 regions 0 ranges 0",
        "copy-tile-mappings #2 -> #2",
        "copy-tiles #2 <- #1 flags 0x2",
        "update-tiles #2 tiles 1 bytes 8 flags 0x1",
        "resize-tile-pool #1 131072",
        "tiled-resource-barrier #2 -> none",
        "begin-event \"pass\" 1",
        "marker \"point\" 2",
        "end-event",
        "write-subresource #2#0 bytes 8",
        "acquire-keyed-mutex #2 key 4 timeout 10",
        "release-keyed-mutex #2 key 5",
        "events 17",
    ] {
        assert!(
            events.text.contains(expected),
            "missing {expected:?} in {}",
            events.text
        );
    }
    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    assert!(
        validate.text.contains("tileOperations 1"),
        "{}",
        validate.text
    );
}

#[test]
fn direct3d11_replay_validates_content_override_shape() {
    let dir = TempDir::new("replay-override");
    let capture = dir.path().join("capture.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let bad = dir.path().join("bad.raw");
    std::fs::write(&bad, vec![0u8; 15]).unwrap();
    let reply = run_command(format!(
        "replay {quoted_capture} --content 4={}",
        quoted(&bad)
    ));
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(reply.text.contains("expected 16"), "{}", reply.text);
    let shader = dir.path().join("shader.dxbc");
    std::fs::write(&shader, vec![0u8; 32]).unwrap();
    let reply = run_command(format!(
        "replay {quoted_capture} --shader 1={}",
        quoted(&shader)
    ));
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(
        reply.text.contains("Direct3D 11 shader 1 is missing"),
        "{}",
        reply.text
    );
    let edit = dir.path().join("edit.raw");
    std::fs::write(&edit, vec![4u8; 15]).unwrap();
    let reply = run_command(format!(
        "replay {quoted_capture} --edit 2:4={}",
        quoted(&edit)
    ));
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(
        reply.text.contains("event 2 does not exist") || reply.text.contains("expected"),
        "{}",
        reply.text
    );
    let bad_tolerance = run_command(format!("replay {quoted_capture} --image-tolerance nan"));
    assert_eq!(bad_tolerance.code, 1, "{}", bad_tolerance.text);
    assert!(
        bad_tolerance
            .text
            .contains("must be finite and nonnegative"),
        "{}",
        bad_tolerance.text
    );
    let missing_event = run_command(format!("replay {quoted_capture} --event 99"));
    assert_eq!(missing_event.code, 1, "{}", missing_event.text);
    assert!(
        missing_event.text.contains("has no event 99"),
        "{}",
        missing_event.text
    );
    let missing_image = run_command(format!("replay {quoted_capture} --image 99"));
    assert_eq!(missing_image.code, 1, "{}", missing_image.text);
    assert!(
        missing_image.text.contains("has no resource 99"),
        "{}",
        missing_image.text
    );
    let boundary_edit = run_command(format!(
        "replay {quoted_capture} --event 1 --edit 1:4={}",
        quoted(&edit)
    ));
    assert_eq!(boundary_edit.code, 1, "{}", boundary_edit.text);
    assert!(
        boundary_edit
            .text
            .contains("content edits by event cannot be combined with a replay boundary"),
        "{}",
        boundary_edit.text
    );
}

#[test]
fn direct3d11_shaders_report_external_pdb_source_info_and_line_table() {
    let dir = TempDir::new("shaders-pdb");
    let capture = dir.path().join("capture.lcap");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../lampas-shader/tests/fixtures");
    let bytecode = std::fs::read(fixture.join("dxbc_debug_stripped.cso")).unwrap();
    let name = lampas_shader::direct3d::debug_path(&bytecode).expect("DXBC debug path");
    let pdb = std::fs::read(fixture.join("dxbc_debug.pdb")).unwrap();
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Shader {
            id: id(7),
            shader: md::Shader {
                stage: md::ShaderStage::Pixel,
                bytecode,
                stream_output: None,
                class_linkage: None,
            },
        },
        md::Record::DebugFile(lampas_model::direct3d::DebugFile {
            path: name,
            data: pdb,
        }),
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let text = run_command(format!("shaders {quoted_capture}"));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(text.text.contains(" hlsl "), "{}", text.text);
    assert!(
        text.text.contains("source=") || text.text.contains("cbuffer Frame"),
        "{}",
        text.text
    );
    assert!(
        text.text.contains("line owner=shader:7 offset=168 file="),
        "{}",
        text.text
    );
    assert!(text.text.contains("line=24 column=5"), "{}", text.text);
    let json = run_command(format!("shaders {quoted_capture} --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    let shader = &parsed["shaders"][0];
    assert_eq!(shader["language"], "hlsl");
    assert!(
        shader["source"]
            .as_str()
            .is_some_and(|source| source.contains("cbuffer Frame")),
        "{shader}"
    );
    assert_eq!(shader["line_table"][0]["offset"], 0xa8);
    assert_eq!(shader["line_table"][0]["line"], 24);
    assert_eq!(shader["line_table"][0]["column"], 5);
}

#[test]
fn direct3d11_lists_and_dumps_shaders() {
    let dir = TempDir::new("shaders");
    let capture = dir.path().join("capture.lcap");
    let mut shader = vec![0u8; 32];
    shader[..4].copy_from_slice(b"DXBC");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xb000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Shader {
            id: id(7),
            shader: md::Shader {
                stage: md::ShaderStage::Vertex,
                bytecode: shader.clone(),
                stream_output: None,
                class_linkage: None,
            },
        },
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let shaders = run_command(format!("shaders {quoted_capture}"));
    assert_eq!(shaders.code, 0, "{}", shaders.text);
    assert!(
        shaders.text.contains("shader:7 vs 32 -"),
        "{}",
        shaders.text
    );
    assert!(shaders.text.contains("shaders 1"), "{}", shaders.text);
    let dump = dir.path().join("dump");
    let dumped = run_command(format!("shaders {quoted_capture} --dump {}", quoted(&dump)));
    assert_eq!(dumped.code, 0, "{}", dumped.text);
    assert!(
        dumped.text.contains("dxbc ") && dumped.text.contains("files=1"),
        "{}",
        dumped.text
    );
    assert_eq!(
        std::fs::read(dump.join("shader-7-vs.dxbc")).unwrap(),
        shader
    );
    let json = run_command(format!("shaders {quoted_capture} --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["shaders"][0]["id"], 7);
    assert_eq!(parsed["shaders"][0]["owner"], "shader:7");
    assert_eq!(parsed["shaders"][0]["stage"], "vs");
    assert_eq!(parsed["shaders"][0]["bytes"], 32);
    assert_eq!(parsed["shaders"][0]["stream_output"], false);
    assert!(parsed["shaders"][0]["class_linkage"].is_null());
    let reflection = run_command(format!("reflection {quoted_capture} --json"));
    assert_eq!(reflection.code, 0, "{}", reflection.text);
    let parsed: serde_json::Value = serde_json::from_str(&reflection.text).unwrap();
    assert_eq!(parsed["shaders"][0]["label"], "shader:7");
    assert_eq!(parsed["shaders"][0]["stage"], "vertex");
    assert!(parsed["shaders"][0]["issue"].is_string());
}

fn write_minimal_capture(path: &Path, fill: u8) {
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 4,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            data: vec![fill; 4],
        },
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_reports_neutral_draw_usage_history_geometry_pipelines_and_submissions() {
    let dir = TempDir::new("query");
    let capture = dir.path().join("capture.lcap");
    let mut vertices = Vec::new();
    for vertex in [[1.0f32, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]] {
        for component in vertex {
            vertices.extend_from_slice(&component.to_le_bytes());
        }
    }
    let indices: Vec<u8> = [2u16, 1, 0]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let start_pixel = [10u8, 20, 30, 255];
    let end_pixel = [40u8, 80, 120, 255];
    let start_image: Vec<u8> = start_pixel.iter().cycle().take(16).copied().collect();
    let end_image: Vec<u8> = end_pixel.iter().cycle().take(16).copied().collect();
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 36,
                    usage: 0,
                    bind_flags: 1,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 6,
                    usage: 0,
                    bind_flags: 2,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(4),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 2,
                    height: 2,
                    mip_levels: 1,
                    array_size: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 32,
                    cpu_access_flags: 0,
                    misc_flags: 0,

                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::View {
            id: id(5),
            view: md::View {
                resource: id(4),
                kind: md::ViewKind::RenderTarget,
                desc: md::ViewDesc::default(),
            },
        },
        md::Record::Shader {
            id: id(6),
            shader: md::Shader {
                stage: md::ShaderStage::Vertex,
                bytecode: vec![1, 2],
                stream_output: None,
                class_linkage: None,
            },
        },
        md::Record::Shader {
            id: id(7),
            shader: md::Shader {
                stage: md::ShaderStage::Pixel,
                bytecode: vec![3],
                stream_output: None,
                class_linkage: None,
            },
        },
        md::Record::InputLayout {
            id: id(8),
            layout: md::InputLayout {
                elements: vec![md::InputElement {
                    semantic_name: "POSITION".to_owned(),
                    semantic_index: 0,
                    format: 6,
                    input_slot: 0,
                    aligned_byte_offset: 0,
                    input_slot_class: 0,
                    instance_data_step_rate: 0,
                }],
                shader_bytecode: vec![1, 2],
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SetInputLayout(Some(id(8))),
                md::Command::SetVertexBuffers {
                    start_slot: 0,
                    slots: vec![Some(md::VertexBufferSlot {
                        resource: id(1),
                        offset: 0,
                        stride: 12,
                    })],
                },
                md::Command::SetIndexBuffer {
                    resource: Some(id(2)),
                    format: 57,
                    offset: 0,
                },
                md::Command::SetPrimitiveTopology(4),
                md::Command::SetShader {
                    stage: md::ShaderStage::Vertex,
                    shader: Some(id(6)),
                    class_instances: Vec::new(),
                },
                md::Command::SetShader {
                    stage: md::ShaderStage::Pixel,
                    shader: Some(id(7)),
                    class_instances: Vec::new(),
                },
                md::Command::SetRenderTargets {
                    render_targets: vec![Some(id(5))],
                    depth_stencil: None,
                },
                md::Command::SetViewports(vec![lampas_model::direct3d::Viewport {
                    top_left_x: 0.0,
                    top_left_y: 0.0,
                    width: 2.0,
                    height: 2.0,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }]),
                md::Command::DrawIndexed {
                    index_count: 3,
                    start_index: 0,
                    base_vertex: 0,
                },
                md::Command::ClearRenderTargetView {
                    view: id(5),
                    color: [0.0, 0.0, 0.0, 1.0],
                },
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::Present {
            frame: 1,
            present: md::Present {
                swapchain: id(9),
                image_index: 1,
                image: id(4),
                sync_interval: 1,
                flags: 0,
            },
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: vertices,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(2),
            data: indices,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(4),
            data: start_image,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(4),
            data: end_image,
        },
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);

    let draw = run_command(format!("draw {quoted_capture} 9"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    for expected in [
        "frame 1 event 9",
        "command draw-indexed indices 3 first-index 0 base-vertex 0",
        "pipeline 6",
        "pipeline-graphics vs=#6 ps=#7 gs=none hs=none ds=none cs=none input=#8 topology=4",
        "render-targets view:#5(resource #4) depth none",
        "topology 4 vertex-buffers 1 index-buffer 2@0 format 57 viewports 1 scissors 0 stencil-ref 0",
        "vertex-buffer 0 resource 1 offset 0 stride 12",
        "raster polygon=SOLID cull=BACK front=CLOCKWISE bias=0 biasClamp=0 slopeBias=0 depthClip=1 scissor=0 multisample=1 antialiasedLine=0 forcedSamples=0 conservative=0",
        "blend alphaToCoverage=0 independent=0 sampleMask=0xffffffff targets=8",
        "depth test=1 write=1 cmp=LESS",
        "viewport 0 0,0,2,2 depth=0,1",
        "vertexInput 0 binding=0 format=R32G32B32_SFLOAT offset=0 step=0 rate=0 semantic=POSITION0",
    ] {
        assert!(
            draw.text.contains(expected),
            "missing {expected:?} in {}",
            draw.text
        );
    }

    let usage = run_command(format!("usage {quoted_capture} 4"));
    assert_eq!(usage.code, 0, "{}", usage.text);
    assert!(
        usage.text.contains("resource 4 texture2d -"),
        "{}",
        usage.text
    );
    assert!(
        usage.text.contains("7 state render-targets 1 depth none"),
        "{}",
        usage.text
    );
    assert!(
        usage
            .text
            .contains("9 write draw-indexed indices 3 first-index 0 base-vertex 0"),
        "{}",
        usage.text
    );
    assert!(
        usage
            .text
            .contains("10 write clear-render-target #5 color 0 0 0 1"),
        "{}",
        usage.text
    );
    let buffer_usage = run_command(format!("usage {quoted_capture} 1"));
    assert!(
        buffer_usage
            .text
            .contains("2 read vertex-buffers slot 0 count 1"),
        "{}",
        buffer_usage.text
    );
    let used = run_command(format!("resources {quoted_capture} --event 7"));
    assert!(
        used.text.contains("resource 4 kind texture2d"),
        "{}",
        used.text
    );
    assert!(
        !used.text.contains("resource 1 kind buffer"),
        "{}",
        used.text
    );

    let history = run_command(format!("history {quoted_capture} 1 0"));
    assert_eq!(history.code, 0, "{}", history.text);
    for expected in [
        "image 4 VK_FORMAT_R8G8B8A8_UNORM 2x2 pixel 1,0",
        "mip=0 layer=0 aspect=color samples=1 writers=2",
        "event 9 draw \"draw-indexed indices 3 first-index 0 base-vertex 0\"",
        "event 10 clear",
        "firstChange -",
    ] {
        assert!(
            history.text.contains(expected),
            "missing {expected:?} in {}",
            history.text
        );
    }

    let geometry = run_command(format!("geometry {quoted_capture} 9"));
    assert_eq!(geometry.code, 0, "{}", geometry.text);
    for expected in [
        "event 9 draw \"draw-indexed indices 3 first-index 0 base-vertex 0\"",
        "sub=0 of 1 indices elements=3 instances=1 firstInstance=0 firstElement=0 vertexOffset=0 instance=0 shown=3 skipped=0",
        "column location=0 binding=0 format=R32G32B32_SFLOAT components=3",
        "index vertex a0",
        "2 2 7,8,9",
        "1 1 4,5,6",
        "0 0 1,2,3",
    ] {
        assert!(
            geometry.text.contains(expected),
            "missing {expected:?} in {}",
            geometry.text
        );
    }
    let json = run_command(format!("geometry {quoted_capture} 9 --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["event"], 9);
    assert_eq!(parsed["draw"]["indexed"], true);
    assert_eq!(parsed["draw"]["indirect"], false);
    assert_eq!(parsed["draw"]["sub"], 0);
    assert_eq!(parsed["draw"]["subdraws"], 1);
    assert_eq!(parsed["draw"]["elements"], 3);
    assert_eq!(parsed["draw"]["instances"], 1);
    assert_eq!(parsed["draw"]["shown"], 3);
    assert_eq!(parsed["draw"]["columns"][0]["location"], 0);
    assert_eq!(parsed["draw"]["columns"][0]["binding"], 0);
    assert_eq!(
        parsed["draw"]["columns"][0]["format"],
        "VK_FORMAT_R32G32B32_SFLOAT"
    );
    assert_eq!(parsed["draw"]["columns"][0]["components"], 3);
    assert_eq!(parsed["draw"]["rows"][0]["index"], 2);
    assert_eq!(parsed["draw"]["rows"][0]["vertex"], 2);
    assert_eq!(parsed["draw"]["rows"][0]["values"][0][0], 7.0);
    assert_eq!(parsed["draw"]["rows"][0]["values"][0][2], 9.0);

    let pipelines = run_command(format!("pipelines {quoted_capture}"));
    assert!(
        pipelines.text.contains("6 shader stage=vs bytes=2"),
        "{}",
        pipelines.text
    );
    assert!(
        pipelines.text.contains("7 shader stage=ps bytes=1"),
        "{}",
        pipelines.text
    );
    let submissions = run_command(format!("submissions {quoted_capture}"));
    assert!(
        submissions.text.contains("1 execute 0 commands 10"),
        "{}",
        submissions.text
    );
    assert!(
        submissions
            .text
            .contains("2 present - swapchain 9 image 4 image-index 1 sync 1 flags 0x0"),
        "{}",
        submissions.text
    );
    let pipelines_json = run_command(format!("pipelines {quoted_capture} --json"));
    assert_eq!(pipelines_json.code, 0, "{}", pipelines_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&pipelines_json.text).unwrap();
    assert_eq!(parsed["pipelines"][0]["id"], 6);
    assert_eq!(parsed["pipelines"][0]["kind"], "shader");
    assert_eq!(parsed["pipelines"][0]["fields"]["stage"], "vs");
    assert_eq!(parsed["pipelines"][0]["fields"]["bytes"], "2");
    assert_eq!(parsed["pipelines"][1]["id"], 7);
    let submissions_json = run_command(format!("submissions {quoted_capture} --json"));
    assert_eq!(submissions_json.code, 0, "{}", submissions_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&submissions_json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["submissions"][0]["sequence"], 1);
    assert_eq!(parsed["submissions"][0]["kind"], "execute");
    assert_eq!(parsed["submissions"][0]["detail"], "commands 10");
    assert_eq!(parsed["submissions"][1]["kind"], "present");
    assert!(
        parsed["submissions"][1]["detail"]
            .as_str()
            .unwrap()
            .contains("swapchain 9")
    );
    let timing = run_command(format!("timing {quoted_capture}"));
    assert!(timing.text.contains("timing 0"), "{}", timing.text);

    let history_json = run_command(format!("history {quoted_capture} 1 0 --json"));
    assert_eq!(history_json.code, 0, "{}", history_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&history_json.text).unwrap();
    assert_eq!(parsed["image"], 4);
    assert_eq!(parsed["format"], "VK_FORMAT_R8G8B8A8_UNORM");
    assert_eq!(parsed["extent"], serde_json::json!([2, 2, 1]));
    assert_eq!(parsed["x"], 1);
    assert_eq!(parsed["y"], 0);
    assert_eq!(parsed["aspect"], "color");
    assert_eq!(parsed["writers"][0]["event"], 9);
    assert_eq!(parsed["writers"][0]["kind"], "draw");
    assert!(parsed["entries"].as_array().unwrap().len() >= 2);
    assert!(parsed["entries"][0]["writer"]["event"].as_u64().is_some());

    let timing_json = run_command(format!("timing {quoted_capture} --json"));
    assert_eq!(timing_json.code, 0, "{}", timing_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&timing_json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["timestamp_frequency"], 0);
}

#[test]
fn direct3d11_timing_decodes_captured_query_results() {
    let dir = TempDir::new("timing");
    let capture = dir.path().join("capture.lcap");
    let mut disjoint = 1_000_000_000u64.to_le_bytes().to_vec();
    disjoint.extend_from_slice(&0u32.to_le_bytes());
    disjoint.extend_from_slice(&0u32.to_le_bytes());
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Query {
            id: id(10),
            desc: md::QueryDesc {
                query: 3,
                misc_flags: 0,
                context_type: 0,
            },
            predicate: false,
        },
        md::Record::Query {
            id: id(11),
            desc: md::QueryDesc {
                query: 2,
                misc_flags: 0,
                context_type: 0,
            },
            predicate: false,
        },
        md::Record::FrameBegin(1),
        md::Record::QueryResult {
            frame: 1,
            result: md::QueryResult {
                query: id(10),
                query_type: 3,
                event: 1,
                data: disjoint,
            },
        },
        md::Record::QueryResult {
            frame: 1,
            result: md::QueryResult {
                query: id(11),
                query_type: 2,
                event: 2,
                data: 250_000_000u64.to_le_bytes().to_vec(),
            },
        },
        md::Record::QueryResult {
            frame: 1,
            result: md::QueryResult {
                query: id(11),
                query_type: 2,
                event: 3,
                data: 750_000_000u64.to_le_bytes().to_vec(),
            },
        },
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::EndQuery(id(10)),
                md::Command::EndQuery(id(11)),
                md::Command::EndQuery(id(11)),
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(&capture, &records).unwrap();
    let timing = run_command(format!("timing {}", quoted(&capture)));
    assert_eq!(timing.code, 0, "{}", timing.text);
    for expected in [
        "timestamp-frequency 1000000000",
        "event heap query ticks ns",
        "2 11 0 250000000 250000000",
        "3 11 0 750000000 750000000",
        "timestamps 2",
        "queries 3",
        "query 10 type 3 counters 2 values 1000000000,0",
        "query 11 type 2 counters 1 values 250000000",
        "query 11 type 2 counters 1 values 750000000",
    ] {
        assert!(
            timing.text.contains(expected),
            "missing {expected:?} in {}",
            timing.text
        );
    }
}

fn write_texture_capture(path: &Path, data: [u8; 16]) {
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(4),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 2,
                    height: 2,
                    mip_levels: 1,
                    array_size: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(4),
            data: data.to_vec(),
        },
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_diff_compares_image_content_with_tolerance_and_heatmaps() {
    let dir = TempDir::new("diff-image");
    let left = dir.path().join("left.lcap");
    let right = dir.path().join("right.lcap");
    let alpha = dir.path().join("alpha.lcap");
    let heatmaps = dir.path().join("heatmaps");
    let left_data = [
        10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
    ];
    let mut right_data = left_data;
    right_data[12] = 101;
    let mut alpha_data = left_data;
    alpha_data[3] = 128;
    write_texture_capture(&left, left_data);
    write_texture_capture(&right, right_data);
    write_texture_capture(&alpha, alpha_data);
    let left = quoted(&left);
    let right = quoted(&right);
    let alpha = quoted(&alpha);

    let strict = run_command(format!(
        "diff {left} {right} --content --diff-out {}",
        quoted(&heatmaps)
    ));
    assert_eq!(strict.code, 0, "{}", strict.text);
    assert!(strict.text.contains("identical 0"), "{}", strict.text);
    assert!(
        strict.text.contains("contentDivergences 1"),
        "{}",
        strict.text
    );
    assert!(
        strict
            .text
            .contains("image texture#0 end \"color mip=0 layer=0 sample=0\""),
        "{}",
        strict.text
    );
    assert!(
        strict
            .text
            .contains("pixels=4 differingPixels=1 differingRatio=0.25"),
        "{}",
        strict.text
    );
    assert!(
        strict.text.contains("bounds=1,1,0..1,1,0") && strict.text.contains("firstMismatch=1,1,0"),
        "{}",
        strict.text
    );
    assert!(
        strict.text.contains(
            "imageChannel texture#0 end \"color mip=0 layer=0 sample=0\" name=r differing=1"
        ),
        "{}",
        strict.text
    );
    let files: Vec<_> = std::fs::read_dir(&heatmaps)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1);
    assert_eq!(
        &std::fs::read(files.first().unwrap()).unwrap()[..8],
        &[137, 80, 78, 71, 13, 10, 26, 10]
    );
    let existing = run_command(format!(
        "diff {left} {right} --content --diff-out {}",
        quoted(&heatmaps)
    ));
    assert_eq!(existing.code, 1, "{}", existing.text);
    assert!(existing.text.contains("exists"), "{}", existing.text);
    let overwrite = run_command(format!(
        "diff {left} {right} --content --diff-out {} --force",
        quoted(&heatmaps)
    ));
    assert_eq!(overwrite.code, 0, "{}", overwrite.text);

    let json = run_command(format!("diff {left} {right} --content --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["content_count"], 1);
    let divergence = &parsed["content_divergences"][0];
    assert_eq!(divergence["slot"], "color mip=0 layer=0 sample=0");
    assert_eq!(divergence["image"]["differing_pixels"], 1);
    assert_eq!(divergence["image"]["pixels"], 4);
    assert_eq!(divergence["image"]["channels"], 4);
    assert_eq!(
        divergence["image"]["first_mismatch"],
        serde_json::json!([1, 1, 0])
    );
    assert_eq!(divergence["image"]["within_tolerance"], false);
    assert_eq!(divergence["image"]["channel_differences"][0]["name"], "r");
    assert_eq!(
        divergence["image"]["channel_differences"][0]["differing"],
        1
    );
    assert!(divergence["differing_bytes"].as_u64().unwrap() > 0);

    let tolerant = run_command(format!(
        "diff {left} {right} --content --image-tolerance 0.004"
    ));
    assert_eq!(tolerant.code, 0, "{}", tolerant.text);
    assert!(tolerant.text.contains("identical 1"), "{}", tolerant.text);
    assert!(
        tolerant.text.contains("contentDivergences 0"),
        "{}",
        tolerant.text
    );
    let tolerant_ok = run_command(format!(
        "diff {left} {right} --content --image-tolerance 0.004 --fail-on-difference"
    ));
    assert_eq!(tolerant_ok.code, 0, "{}", tolerant_ok.text);
    let strict_failed = run_command(format!(
        "diff {left} {right} --content --fail-on-difference"
    ));
    assert_eq!(strict_failed.code, 3, "{}", strict_failed.text);

    let alpha_diff = run_command(format!("diff {left} {alpha} --content --json"));
    let invalid = run_command(format!(
        "diff {left} {right} --content --image-tolerance nan"
    ));
    assert_eq!(invalid.code, 1, "{}", invalid.text);
    assert!(
        invalid.text.contains("must be finite and nonnegative"),
        "{}",
        invalid.text
    );
    assert_eq!(alpha_diff.code, 0, "{}", alpha_diff.text);
    let parsed: serde_json::Value = serde_json::from_str(&alpha_diff.text).unwrap();
    assert_eq!(
        parsed["content_divergences"][0]["image"]["differing_pixels"],
        1
    );
    let ignored = run_command(format!("diff {left} {alpha} --content --ignore-alpha"));
    assert_eq!(ignored.code, 0, "{}", ignored.text);
    assert!(ignored.text.contains("identical 1"), "{}", ignored.text);
}

#[test]
fn direct3d11_diff_compares_multisample_planar_and_combined_depth_images() {
    let dir = TempDir::new("diff-aspects");
    let write = |path: &Path, texture: md::Texture2DDesc, data: Vec<u8>| {
        let records = vec![
            md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md::Record::Device(md::DeviceInfo {
                name: "adapter".to_owned(),
                adapter_luid: 1,
                feature_level: 0xb000,
            }),
            md::Record::Resource {
                id: id(4),
                resource: md::ResourceDesc {
                    kind: md::ResourceKind::Texture2D(texture),
                    initial: None,
                },
            },
            md::Record::FrameBegin(1),
            md::Record::Commands {
                frame: 1,
                commands: Vec::new(),
            },
            md::Record::FrameEnd(1),
            md::Record::Content {
                frame: 1,
                stage: ContentStage::End,
                resource: id(4),
                data,
            },
        ];
        d3d11::write(path, &records).unwrap();
    };
    let texture = |format, sample_count, bind_flags| md::Texture2DDesc {
        width: 2,
        height: 2,
        mip_levels: 1,
        array_size: 1,
        format,
        sample_count,
        sample_quality: 0,
        usage: 0,
        bind_flags,
        cpu_access_flags: 0,
        misc_flags: 0,
        layout: 0,
    };

    let msaa_left = dir.path().join("msaa-left.lcap");
    let msaa_right = dir.path().join("msaa-right.lcap");
    let mut msaa_data = Vec::new();
    for sample in 0..4u8 {
        for pixel in 0..4u8 {
            msaa_data.extend_from_slice(&[sample * 20 + pixel, 10, 20, 255]);
        }
    }
    let mut changed_msaa = msaa_data.clone();
    changed_msaa[2 * 16] = changed_msaa[2 * 16].saturating_add(5);
    write(&msaa_left, texture(28, 4, 32), msaa_data);
    write(&msaa_right, texture(28, 4, 32), changed_msaa);
    let json = run_command(format!(
        "diff {} {} --content --json",
        quoted(&msaa_left),
        quoted(&msaa_right)
    ));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["content_count"], 1, "{}", json.text);
    assert_eq!(
        parsed["content_divergences"][0]["slot"],
        "color mip=0 layer=0 sample=2"
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["differing_pixels"],
        1
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["extent"],
        serde_json::json!([2, 2, 1])
    );
    let tolerant = run_command(format!(
        "diff {} {} --content --image-tolerance 0.02",
        quoted(&msaa_left),
        quoted(&msaa_right)
    ));
    assert_eq!(tolerant.code, 0, "{}", tolerant.text);
    assert!(tolerant.text.contains("identical 1"), "{}", tolerant.text);

    let planar_left = dir.path().join("planar-left.lcap");
    let planar_right = dir.path().join("planar-right.lcap");
    write(
        &planar_left,
        texture(103, 1, 32),
        vec![16, 16, 235, 235, 128, 128],
    );
    write(
        &planar_right,
        texture(103, 1, 32),
        vec![16, 16, 235, 235, 129, 128],
    );
    let planar = run_command(format!(
        "diff {} {} --content --json",
        quoted(&planar_left),
        quoted(&planar_right)
    ));
    assert_eq!(planar.code, 0, "{}", planar.text);
    let parsed: serde_json::Value = serde_json::from_str(&planar.text).unwrap();
    assert_eq!(parsed["content_count"], 1, "{}", planar.text);
    assert_eq!(
        parsed["content_divergences"][0]["slot"],
        "plane 1 mip=0 layer=0 sample=0"
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["aspect"],
        "plane 1"
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["differing_pixels"],
        1
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["channel_differences"][0]["name"],
        "u"
    );

    let depth_stencil = vec![1, 0, 0, 5, 2, 0, 0, 6, 3, 0, 0, 7, 4, 0, 0, 8];
    let base = dir.path().join("ds-base.lcap");
    let stencil = dir.path().join("ds-stencil.lcap");
    let depth = dir.path().join("ds-depth.lcap");
    let mut stencil_data = depth_stencil.clone();
    stencil_data[3] = 9;
    let mut depth_data = depth_stencil.clone();
    depth_data[0] = 4;
    write(&base, texture(45, 1, 64), depth_stencil);
    write(&stencil, texture(45, 1, 64), stencil_data);
    write(&depth, texture(45, 1, 64), depth_data);
    let stencil_diff = run_command(format!(
        "diff {} {} --content --json",
        quoted(&base),
        quoted(&stencil)
    ));
    assert_eq!(stencil_diff.code, 0, "{}", stencil_diff.text);
    let parsed: serde_json::Value = serde_json::from_str(&stencil_diff.text).unwrap();
    assert_eq!(parsed["content_count"], 1, "{}", stencil_diff.text);
    assert_eq!(
        parsed["content_divergences"][0]["slot"],
        "stencil mip=0 layer=0 sample=0"
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["aspect"],
        "stencil"
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["differing_pixels"],
        1
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["channel_differences"][0]["name"],
        "stencil"
    );
    assert_eq!(
        parsed["content_divergences"][0]["image"]["channel_differences"][0]["max_absolute_error"],
        4.0
    );
    let depth_diff = run_command(format!(
        "diff {} {} --content --json",
        quoted(&base),
        quoted(&depth)
    ));
    assert_eq!(depth_diff.code, 0, "{}", depth_diff.text);
    let parsed: serde_json::Value = serde_json::from_str(&depth_diff.text).unwrap();
    assert_eq!(parsed["content_count"], 1, "{}", depth_diff.text);
    assert_eq!(
        parsed["content_divergences"][0]["slot"],
        "depth mip=0 layer=0 sample=0"
    );
    assert_eq!(parsed["content_divergences"][0]["image"]["aspect"], "depth");
    assert_eq!(
        parsed["content_divergences"][0]["image"]["channel_differences"][0]["differing"],
        1
    );
    assert!(
        parsed["content_divergences"][0]["image"]["max_absolute_error"]
            .as_f64()
            .unwrap()
            > 1.0e-7
    );
}

#[test]
fn direct3d11_diff_aligns_inserted_and_moved_events() {
    let dir = TempDir::new("diff-events");
    let write = |path: &Path, commands: Vec<md::Command>| {
        let records = vec![
            md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md::Record::Device(md::DeviceInfo {
                name: "adapter".to_owned(),
                adapter_luid: 1,
                feature_level: 0xb000,
            }),
            md::Record::FrameBegin(1),
            md::Record::Commands { frame: 1, commands },
            md::Record::FrameEnd(1),
        ];
        d3d11::write(path, &records).unwrap();
    };
    let draw = |vertex_count| md::Command::Draw {
        vertex_count,
        start_vertex: 0,
    };
    let dispatch = md::Command::Dispatch { x: 1, y: 1, z: 1 };
    let left = dir.path().join("left.lcap");
    let inserted = dir.path().join("inserted.lcap");
    write(&left, vec![draw(3), draw(6), dispatch.clone()]);
    write(&inserted, vec![draw(3), draw(9), draw(6), dispatch.clone()]);
    let json = run_command(format!(
        "diff {} {} --json",
        quoted(&left),
        quoted(&inserted)
    ));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["identical"], false);
    assert_eq!(parsed["event_count"], 0);
    assert_eq!(parsed["only_left_events"].as_array().unwrap().len(), 0);
    assert_eq!(parsed["only_right_events"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["only_right_events"][0]["index"], 1);
    assert_eq!(parsed["only_right_events"][0]["label"], "Draw");
    assert_eq!(parsed["moved_events"].as_array().unwrap().len(), 0);
    let text = run_command(format!("diff {} {}", quoted(&left), quoted(&inserted)));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(text.text.contains("onlyRightEvent 1 Draw"), "{}", text.text);
    assert!(
        text.text.contains("onlyLeftEvents 0\nonlyRightEvents 1"),
        "{}",
        text.text
    );

    let moved = dir.path().join("moved.lcap");
    write(&moved, vec![draw(3), dispatch.clone(), draw(6)]);
    let left_moved = dir.path().join("left-moved.lcap");
    write(&left_moved, vec![draw(3), draw(6), dispatch]);
    let moved_json = run_command(format!(
        "diff {} {} --json",
        quoted(&left_moved),
        quoted(&moved)
    ));
    assert_eq!(moved_json.code, 0, "{}", moved_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&moved_json.text).unwrap();
    assert_eq!(parsed["identical"], false);
    assert_eq!(parsed["event_count"], 0);
    assert_eq!(parsed["only_left_events"].as_array().unwrap().len(), 0);
    assert_eq!(parsed["only_right_events"].as_array().unwrap().len(), 0);
    assert_eq!(parsed["moved_events"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["moved_events"][0]["left_index"], 1);
    assert_eq!(parsed["moved_events"][0]["right_index"], 2);
    assert_eq!(parsed["moved_events"][0]["left"], "Draw");
    let moved_text = run_command(format!("diff {} {}", quoted(&left_moved), quoted(&moved)));
    assert_eq!(moved_text.code, 0, "{}", moved_text.text);
    assert!(
        moved_text
            .text
            .contains("movedEvent 1 2 left=Draw right=Draw"),
        "{}",
        moved_text.text
    );
}

#[test]
fn direct3d11_diff_compares_captures_and_content() {
    let dir = TempDir::new("diff");
    let left = dir.path().join("left.lcap");
    let right = dir.path().join("right.lcap");
    write_minimal_capture(&left, 1);
    write_minimal_capture(&right, 1);
    let same = run_command(format!("diff {} {}", quoted(&left), quoted(&right)));
    assert_eq!(same.code, 0, "{}", same.text);
    assert!(same.text.contains("identical 1"), "{}", same.text);
    assert!(same.text.contains("resources 1 1 1"), "{}", same.text);
    assert!(same.text.contains("contentDivergences 0"), "{}", same.text);
    std::fs::remove_file(&right).unwrap();
    write_minimal_capture(&right, 2);
    let metadata = run_command(format!("diff {} {}", quoted(&left), quoted(&right)));
    assert_eq!(metadata.code, 0, "{}", metadata.text);
    assert!(metadata.text.contains("identical 1"), "{}", metadata.text);
    assert!(
        metadata.text.contains("contentDivergences 0"),
        "{}",
        metadata.text
    );
    let different = run_command(format!(
        "diff {} {} --content",
        quoted(&left),
        quoted(&right)
    ));
    assert_eq!(different.code, 0, "{}", different.text);
    assert!(different.text.contains("identical 0"), "{}", different.text);
    assert!(
        different
            .text
            .contains("content buffer#0 end buffer firstByte=0 left=0x01 right=0x02"),
        "{}",
        different.text
    );
    let json = run_command(format!(
        "diff {} {} --content --json",
        quoted(&left),
        quoted(&right)
    ));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["identical"], false);
    assert_eq!(parsed["left_frame"], 1);
    assert_eq!(parsed["right_frame"], 1);
    assert_eq!(parsed["content_count"], 1);
    assert_eq!(parsed["content_divergences"][0]["stage"], "end");
    assert_eq!(
        parsed["content_divergences"][0]["first_difference"]["left"],
        1
    );
    assert_eq!(
        parsed["content_divergences"][0]["first_difference"]["right"],
        2
    );
    let failing = run_command(format!(
        "diff {} {} --content --fail-on-difference",
        quoted(&left),
        quoted(&right)
    ));
    assert_eq!(failing.code, 3, "{}", failing.text);
    assert!(
        failing.text.contains("contentDivergences 1"),
        "{}",
        failing.text
    );
}

#[test]
fn direct3d11_geometry_expands_command_lists_with_per_draw_layouts() {
    let dir = TempDir::new("command-list-geometry");
    let capture = dir.path().join("commands.lcap");
    let mut first = Vec::new();
    for vertex in [[1.0f32, 2.0, 3.0], [4.0, 5.0, 6.0]] {
        for component in vertex {
            first.extend_from_slice(&component.to_le_bytes());
        }
    }
    let mut second = Vec::new();
    for vertex in [[7.0f32, 8.0], [9.0, 10.0]] {
        for component in vertex {
            second.extend_from_slice(&component.to_le_bytes());
        }
    }
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 24,
                    usage: 0,
                    bind_flags: 1,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 16,
                    usage: 0,
                    bind_flags: 1,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Shader {
            id: id(7),
            shader: md::Shader {
                stage: md::ShaderStage::Vertex,
                bytecode: vec![1, 2],
                stream_output: None,
                class_linkage: None,
            },
        },
        md::Record::InputLayout {
            id: id(8),
            layout: md::InputLayout {
                elements: vec![md::InputElement {
                    semantic_name: "POSITION".to_owned(),
                    semantic_index: 0,
                    format: 6,
                    input_slot: 0,
                    aligned_byte_offset: 0,
                    input_slot_class: 0,
                    instance_data_step_rate: 0,
                }],
                shader_bytecode: vec![1, 2],
            },
        },
        md::Record::InputLayout {
            id: id(9),
            layout: md::InputLayout {
                elements: vec![md::InputElement {
                    semantic_name: "TEXCOORD".to_owned(),
                    semantic_index: 0,
                    format: 16,
                    input_slot: 0,
                    aligned_byte_offset: 0,
                    input_slot_class: 0,
                    instance_data_step_rate: 0,
                }],
                shader_bytecode: vec![1, 2],
            },
        },
        md::Record::CommandList {
            id: id(20),
            list: md::CommandList {
                origin: 0,
                restore_state: false,
                commands: vec![
                    md::Command::SetInputLayout(Some(id(8))),
                    md::Command::SetVertexBuffers {
                        start_slot: 0,
                        slots: vec![Some(md::VertexBufferSlot {
                            resource: id(1),
                            offset: 0,
                            stride: 12,
                        })],
                    },
                    md::Command::SetPrimitiveTopology(4),
                    md::Command::Draw {
                        vertex_count: 2,
                        start_vertex: 0,
                    },
                    md::Command::SetInputLayout(Some(id(9))),
                    md::Command::SetVertexBuffers {
                        start_slot: 0,
                        slots: vec![Some(md::VertexBufferSlot {
                            resource: id(2),
                            offset: 0,
                            stride: 8,
                        })],
                    },
                    md::Command::Draw {
                        vertex_count: 2,
                        start_vertex: 0,
                    },
                ],
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![md::Command::ExecuteCommandList {
                list: id(20),
                restore_state: true,
            }],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: first,
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(2),
            data: second,
        },
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let listing = run_command(format!("geometry {quoted_capture} 1"));
    assert_eq!(listing.code, 0, "{}", listing.text);
    for expected in [
        "event 1 draw \"execute-command-list #20 restore true\"",
        "draws=2 indexed=false columns: sub vertexCount indexCount instanceCount firstVertex firstIndex vertexOffset firstInstance instances",
        "0 2 0 1 0 0 0 0 0..1",
        "1 2 0 1 0 0 0 0 0..1",
    ] {
        assert!(
            listing.text.contains(expected),
            "missing {expected:?} in {}",
            listing.text
        );
    }
    let json = run_command(format!("geometry {quoted_capture} 1 --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["event"], 1);
    assert_eq!(parsed["draw_list"]["indexed"], false);
    assert_eq!(parsed["draw_list"]["draws"].as_array().unwrap().len(), 2);
    assert_eq!(parsed["draw_list"]["draws"][0]["sub"], 0);
    assert_eq!(parsed["draw_list"]["draws"][0]["vertex_count"], 2);
    assert!(parsed["geometries"].is_null());
    let json = run_command(format!("geometry {quoted_capture} 1 --count 2 --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["draw_list"]["draws"].as_array().unwrap().len(), 2);
    assert_eq!(parsed["geometries"].as_array().unwrap().len(), 2);
    assert_eq!(parsed["geometries"][0]["sub"], 0);
    assert_eq!(parsed["geometries"][1]["sub"], 1);
    assert_eq!(parsed["geometries"][1]["rows"][0]["values"][0][0], 7.0);
    let first_draw = run_command(format!("geometry {quoted_capture} 1 --sub 0 --count 2"));
    assert_eq!(first_draw.code, 0, "{}", first_draw.text);
    for expected in [
        "sub=0 of 2 vertices elements=2 instances=1 firstInstance=0 firstElement=0 vertexOffset=0 instance=0 shown=2 skipped=0",
        "column location=0 binding=0 format=R32G32B32_SFLOAT components=3",
        "- 0 1,2,3",
        "- 1 4,5,6",
    ] {
        assert!(
            first_draw.text.contains(expected),
            "missing {expected:?} in {}",
            first_draw.text
        );
    }
    let second_draw = run_command(format!("geometry {quoted_capture} 1 --sub 1 --count 2"));
    assert_eq!(second_draw.code, 0, "{}", second_draw.text);
    for expected in [
        "sub=1 of 2 vertices elements=2 instances=1 firstInstance=0 firstElement=0 vertexOffset=0 instance=0 shown=2 skipped=0",
        "column location=0 binding=0 format=R32G32_SFLOAT components=2",
        "- 0 7,8",
        "- 1 9,10",
    ] {
        assert!(
            second_draw.text.contains(expected),
            "missing {expected:?} in {}",
            second_draw.text
        );
    }
}

#[test]
fn direct3d11_reports_video_processor_and_decoder_events() {
    let dir = TempDir::new("video");
    let capture = dir.path().join("video.lcap");
    let quoted_capture = quoted(&capture);
    let texture = md::Texture2DDesc {
        width: 8,
        height: 8,
        mip_levels: 1,
        array_size: 1,
        format: 103,
        sample_count: 1,
        sample_quality: 0,
        usage: 0,
        bind_flags: 0,
        cpu_access_flags: 0,
        misc_flags: 0,

        layout: 0,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(texture),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(texture),
                initial: None,
            },
        },
        md::Record::Video {
            id: id(10),
            object: md::VideoObject::ProcessorEnumerator(md::VideoProcessorContentDesc {
                input_frame_format: 0,
                input_frame_rate: md::Rational {
                    numerator: 30,
                    denominator: 1,
                },
                input_width: 8,
                input_height: 8,
                output_frame_rate: md::Rational {
                    numerator: 30,
                    denominator: 1,
                },
                output_width: 8,
                output_height: 8,
                usage: 0,
            }),
        },
        md::Record::Video {
            id: id(11),
            object: md::VideoObject::Processor {
                enumerator: id(10),
                rate_conversion_index: 0,
            },
        },
        md::Record::Video {
            id: id(12),
            object: md::VideoObject::ProcessorInputView {
                resource: id(1),
                enumerator: id(10),
                desc: md::VideoProcessorInputViewDesc {
                    fourcc: 0,
                    view_dimension: 1,
                    mip_slice: 0,
                    array_slice: 0,
                },
            },
        },
        md::Record::Video {
            id: id(13),
            object: md::VideoObject::ProcessorOutputView {
                resource: id(2),
                enumerator: id(10),
                desc: md::VideoProcessorOutputViewDesc {
                    view_dimension: 1,
                    mip_slice: 0,
                    first_array_slice: 0,
                    array_size: 0,
                },
            },
        },
        md::Record::Video {
            id: id(14),
            object: md::VideoObject::DecoderOutputView {
                resource: id(2),
                desc: md::VideoDecoderOutputViewDesc {
                    decode_profile: [2; 16],
                    view_dimension: 1,
                    array_slice: 0,
                },
            },
        },
        md::Record::Video {
            id: id(15),
            object: md::VideoObject::Decoder {
                desc: md::VideoDecoderDesc {
                    guid: [2; 16],
                    sample_width: 8,
                    sample_height: 8,
                    output_format: 103,
                },
                config: md::VideoDecoderConfig {
                    bitstream_encryption: [0; 16],
                    mb_control_encryption: [0; 16],
                    residual_difference_encryption: [0; 16],
                    bitstream_raw: 1,
                    mb_control_raster_order: 0,
                    residual_difference_host: 0,
                    spatial_residual8: 0,
                    residual8_subtraction: 0,
                    spatial_host8_or9_clipping: 0,
                    spatial_residual_interleaved: 0,
                    intra_residual_unsigned: 0,
                    residual_difference_accelerator: 0,
                    host_inverse_scan: 0,
                    specific_idct: 0,
                    grouped_coefficients: 0,
                    min_render_target_buff_count: 1,
                    decoder_specific: 0,
                },
            },
        },
        md::Record::Video {
            id: id(16),
            object: md::VideoObject::CryptoSession {
                crypto_type: [3; 16],
                decoder_profile: Some([2; 16]),
                key_exchange_type: [4; 16],
            },
        },
        md::Record::Video {
            id: id(17),
            object: md::VideoObject::AuthenticatedChannel { channel_type: 1 },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::VideoProcessorSetOutputTargetRect {
                    processor: id(11),
                    enable: true,
                    rect: None,
                },
                md::Command::VideoProcessorBlt {
                    processor: id(11),
                    output_view: id(13),
                    output_frame: 0,
                    streams: vec![md::VideoProcessorStream {
                        enable: true,
                        output_index: 0,
                        input_frame_or_field: 0,
                        past_frames: Vec::new(),
                        input_surface: Some(id(12)),
                        future_frames: Vec::new(),
                        past_frames_right: Vec::new(),
                        input_surface_right: None,
                        future_frames_right: Vec::new(),
                    }],
                },
                md::Command::VideoDecoderBeginFrame {
                    decoder: id(15),
                    output_view: id(14),
                    content_key: vec![1, 2],
                },
                md::Command::VideoDecoderGetBuffer {
                    decoder: id(15),
                    buffer_type: 0,
                },
                md::Command::VideoDecoderSubmitBuffers {
                    decoder: id(15),
                    buffers: vec![md::VideoDecoderBuffer {
                        desc: md::VideoDecoderBufferDesc {
                            buffer_type: 0,
                            buffer_index: 0,
                            data_offset: 0,
                            data_size: 1,
                            first_mb_address: 0,
                            mbs_in_buffer: 0,
                            width: 0,
                            height: 0,
                            stride: 0,
                            reserved_bits: 0,
                            iv: Vec::new(),
                            partial_encryption: false,
                            encrypted_block_info: md::EncryptedBlockInfo {
                                encrypted_bytes_at_beginning: 0,
                                bytes_in_skip_pattern: 0,
                                bytes_in_encrypt_pattern: 0,
                            },
                        },
                        contents: vec![3],
                    }],
                },
                md::Command::VideoDecoderReleaseBuffer {
                    decoder: id(15),
                    buffer_type: 0,
                },
                md::Command::VideoDecoderEndFrame { decoder: id(15) },
                md::Command::VideoProcessorSetOutputHdrMetadata {
                    processor: id(11),
                    metadata_type: 1,
                    data: vec![0; 28],
                },
                md::Command::VideoDecoderBeginFrame1 {
                    decoder: id(15),
                    output_view: id(14),
                    content_key: vec![1, 2],
                    histogram_offsets: vec![0, 256],
                    histogram_buffers: vec![None, None],
                },
                md::Command::VideoDecoderSubmitBuffers1 {
                    decoder: id(15),
                    buffers: vec![md::VideoDecoderBuffer1 {
                        desc: md::VideoDecoderBufferDesc1 {
                            buffer_type: 0,
                            data_offset: 0,
                            data_size: 1,
                            iv: vec![7, 8],
                            sub_sample_mapping: vec![md::VideoSubSampleMappingBlock {
                                clear_size: 16,
                                encrypted_size: 32,
                            }],
                        },
                        contents: vec![3],
                    }],
                },
                md::Command::VideoDecoderSubmitBuffers2 {
                    decoder: id(15),
                    buffers: vec![md::VideoDecoderBuffer2 {
                        desc: md::VideoDecoderBufferDesc2 {
                            desc1: md::VideoDecoderBufferDesc1 {
                                buffer_type: 0,
                                data_offset: 0,
                                data_size: 1,
                                iv: Vec::new(),
                                sub_sample_mapping: Vec::new(),
                            },
                            encrypted_stripe_blocks: 1,
                            clear_stripe_blocks: 2,
                        },
                        contents: vec![4],
                    }],
                },
                md::Command::VideoCryptoEncryptionBlt {
                    session: id(16),
                    source: id(1),
                    destination: id(2),
                    iv: vec![5, 6],
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(&capture, &records).unwrap();
    let summary = run_command(format!("summary {quoted_capture}"));
    assert_eq!(summary.code, 0, "{}", summary.text);
    assert!(summary.text.contains("video 8"), "{}", summary.text);
    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    for expected in [
        "event 1 video-processor-output-target-rect #11 enable true",
        "event 2 video-processor-blt #11 view #13 frame 0 streams 1",
        "event 3 video-decoder-begin-frame #15 view #14 key-bytes 2",
        "event 4 video-decoder-get-buffer #15 type 0",
        "event 5 video-decoder-submit-buffers #15 count 1 bytes 1",
        "event 6 video-decoder-release-buffer #15 type 0",
        "event 7 video-decoder-end-frame #15",
        "event 8 video-processor-output-hdr-metadata #11 type 1 bytes 28",
        "event 9 video-decoder-begin-frame1 #15 view #14 key-bytes 2 histograms 2",
        "event 10 video-decoder-submit-buffers1 #15 count 1 bytes 1",
        "event 11 video-decoder-submit-buffers2 #15 count 1 bytes 1",
        "event 12 video-crypto-encryption-blt #16 #1 -> #2 iv-bytes 2",
    ] {
        assert!(
            events.text.contains(expected),
            "missing {expected:?} in {}",
            events.text
        );
    }
    let usage = run_command(format!("usage {quoted_capture} 2"));
    assert_eq!(usage.code, 0, "{}", usage.text);
    assert!(
        usage.text.contains("2 write video-processor-blt")
            || usage.text.contains("2 read video-processor-blt"),
        "{}",
        usage.text
    );
    let used = run_command(format!("resources {quoted_capture} --event 2"));
    assert_eq!(used.code, 0, "{}", used.text);
    assert!(used.text.contains("resource 1"), "{}", used.text);
    assert!(used.text.contains("resource 2"), "{}", used.text);
    let crypto = run_command(format!("usage {quoted_capture} 1"));
    assert_eq!(crypto.code, 0, "{}", crypto.text);
    assert!(
        crypto.text.contains("12 read video-crypto-encryption-blt"),
        "{}",
        crypto.text
    );
    let used_crypto = run_command(format!("resources {quoted_capture} --event 12"));
    assert_eq!(used_crypto.code, 0, "{}", used_crypto.text);
    assert!(
        used_crypto.text.contains("resource 1"),
        "{}",
        used_crypto.text
    );
    assert!(
        used_crypto.text.contains("resource 2"),
        "{}",
        used_crypto.text
    );
}

#[test]
fn shader_trace_rejects_unsupported_direct3d11_stage() {
    let dir = TempDir::new("trace-stage");
    let capture = dir.path().join("capture.lmp");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!(
        "trace {quoted_capture} 1 --stage task --invocation 0 0 0"
    ));
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(
        reply.text.contains(
            "Direct3D 11 shader trace supports only vertex, tessellation control, tessellation evaluation, geometry, fragment and compute stages"
        ),
        "{}",
        reply.text
    );
}

#[test]
fn shader_instrumentation_rejects_unsupported_direct3d11_stage() {
    let dir = TempDir::new("instrumentation-stage");
    let capture = dir.path().join("capture.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!(
        "instrumentation {quoted_capture} --event 1 --stage task"
    ));
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(
        reply.text.contains(
            "Direct3D 11 shader instrumentation supports only vertex, tessellation control, tessellation evaluation, geometry, fragment and compute stages"
        ),
        "{}",
        reply.text
    );
}

#[test]
fn direct3d11_messages_reports_platform_or_event_errors() {
    let dir = TempDir::new("messages");
    let capture = dir.path().join("capture.lcap");
    write_capture(&capture);
    let reply = run_command(format!("messages {} 1", quoted(&capture)));
    assert_eq!(reply.code, 1, "{}", reply.text);
    if cfg!(windows) {
        assert!(
            reply.text.contains(
                "Direct3D 11 shader messages requires a draw or dispatch event, but event 1 is not"
            ),
            "{}",
            reply.text
        );
    } else {
        assert!(
            reply
                .text
                .contains("Direct3D 11 shader messages are only available on Windows"),
            "{}",
            reply.text
        );
    }
}

#[test]
fn direct3d11_stack_reports_event_and_resource_module_offsets() {
    let dir = TempDir::new("stack");
    let capture = dir.path().join("capture.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let event = run_command(format!("stack {quoted_capture} --event 4"));
    assert_eq!(event.code, 0, "{}", event.text);
    assert!(event.text.contains("event 4 stack 1"), "{}", event.text);
    assert!(
        event.text.contains("d3d11-app.exe+0x1200"),
        "{}",
        event.text
    );
    let resource = run_command(format!("stack {quoted_capture} --resource 1"));
    assert_eq!(resource.code, 0, "{}", resource.text);
    assert!(
        resource.text.contains("resource 1 stack 1"),
        "{}",
        resource.text
    );
    assert!(
        resource.text.contains("renderer.dll+0x3400"),
        "{}",
        resource.text
    );
    let missing = run_command(format!("stack {quoted_capture} --resource 2"));
    assert_ne!(missing.code, 0, "{}", missing.text);
    assert!(
        missing
            .text
            .contains("no call stack recorded for resource 2"),
        "{}",
        missing.text
    );
}

#[test]
fn direct3d11_fault_reports_device_removed_reason() {
    let dir = TempDir::new("fault");
    let capture = dir.path().join("capture.lcap");
    write_capture(&capture);
    let quoted_capture = quoted(&capture);
    let reply = run_command(format!("fault {quoted_capture}"));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(reply.text.contains("faults 1"), "{}", reply.text);
    assert!(
        reply.text.contains(
            "fault index=0 frame=1 operation=GetDeviceRemovedReason reason=0x887a0006 description=dxgi-error-device-hung deviceState=hung breadcrumbs=0 pageFault=false"
        ),
        "{}",
        reply.text
    );
}

#[test]
fn direct3d11_tracks_swapped_context_state_in_draw_reports() {
    let dir = TempDir::new("context-swap");
    let capture = dir.path().join("capture.lcap");
    let desc = |level: u32| md::ContextStateDesc {
        flags: 0,
        feature_levels: vec![level, 0xb000],
        sdk_version: 7,
        emulated_interface: Some([1; 16]),
        chosen_feature_level: level,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::ContextState {
            id: id(4),
            desc: desc(0xb000),
        },
        md::Record::ContextState {
            id: id(5),
            desc: desc(0xb100),
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SwapDeviceContextState {
                    state: id(4),
                    previous: None,
                },
                md::Command::SetViewports(vec![lampas_model::direct3d::Viewport {
                    top_left_x: 1.0,
                    top_left_y: 2.0,
                    width: 3.0,
                    height: 4.0,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }]),
                md::Command::SwapDeviceContextState {
                    state: id(5),
                    previous: Some(id(4)),
                },
                md::Command::Draw {
                    vertex_count: 3,
                    start_vertex: 0,
                },
                md::Command::SwapDeviceContextState {
                    state: id(4),
                    previous: Some(id(5)),
                },
                md::Command::Draw {
                    vertex_count: 3,
                    start_vertex: 0,
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let first = run_command(format!("draw {quoted_capture} 4"));
    assert_eq!(first.code, 0, "{}", first.text);
    assert!(first.text.contains("context-state #5"), "{}", first.text);
    assert!(
        first
            .text
            .contains("chosen-feature-level 0xb100 flags 0x0 sdk 7 emulated 01010101-0101-0101-0101-010101010101 feature-levels 0xb100,0xb000"),
        "{}",
        first.text
    );
    assert!(
        first.text.contains(
            "topology none vertex-buffers 0 index-buffer none viewports 0 scissors 0 stencil-ref 0"
        ),
        "{}",
        first.text
    );
    let second = run_command(format!("draw {quoted_capture} 6"));
    assert_eq!(second.code, 0, "{}", second.text);
    assert!(second.text.contains("context-state #4"), "{}", second.text);
    assert!(
        second
            .text
            .contains("chosen-feature-level 0xb000 flags 0x0 sdk 7"),
        "{}",
        second.text
    );
    assert!(
        second.text.contains(
            "topology none vertex-buffers 0 index-buffer none viewports 1 scissors 0 stencil-ref 0"
        ),
        "{}",
        second.text
    );
}

#[test]
fn direct3d11_draw_reports_states_and_reflected_bindings() {
    let dir = TempDir::new("draw-state");
    let capture = dir.path().join("capture.lcap");
    let bytecode = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../lampas-shader/tests/fixtures/dxbc_debug_embedded.cso"),
    )
    .unwrap();
    let blend_target = md::RenderTargetBlendDesc {
        blend_enable: true,
        src_blend: 3,
        dest_blend: 4,
        blend_op: 1,
        src_blend_alpha: 5,
        dest_blend_alpha: 6,
        blend_op_alpha: 1,
        render_target_write_mask: 0x7,
        logic_op_enable: false,
        logic_op: 0,
    };
    let stencil_op = md::StencilOpDesc {
        stencil_fail_op: 1,
        stencil_depth_fail_op: 1,
        stencil_pass_op: 1,
        stencil_func: 8,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 512,
                    usage: 0,
                    bind_flags: 4,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 2,
                    height: 2,
                    mip_levels: 1,
                    array_size: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 8,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::View {
            id: id(20),
            view: md::View {
                resource: id(2),
                kind: md::ViewKind::ShaderResource,
                desc: md::ViewDesc {
                    format: 28,
                    dimension: 4,
                    ..Default::default()
                },
            },
        },
        md::Record::Shader {
            id: id(10),
            shader: md::Shader {
                stage: md::ShaderStage::Pixel,
                bytecode,
                stream_output: None,
                class_linkage: None,
            },
        },
        md::Record::State {
            id: id(21),
            state: md::StateObject::Sampler(md::SamplerDesc {
                filter: 0x15,
                address_u: 3,
                address_v: 3,
                address_w: 3,
                mip_lod_bias: 0.0,
                max_anisotropy: 16,
                comparison_func: 1,
                border_color: [0.0; 4],
                min_lod: 0.0,
                max_lod: 16.0,
            }),
        },
        md::Record::State {
            id: id(22),
            state: md::StateObject::Rasterizer(md::RasterizerDesc {
                fill_mode: 2,
                cull_mode: 2,
                front_counter_clockwise: true,
                depth_bias: 5,
                depth_bias_clamp: 1.0,
                slope_scaled_depth_bias: 2.0,
                depth_clip_enable: false,
                scissor_enable: true,
                multisample_enable: false,
                antialiased_line_enable: true,
                forced_sample_count: 0,
                conservative_raster: 0,
            }),
        },
        md::Record::State {
            id: id(23),
            state: md::StateObject::Blend(Box::new(md::BlendDesc {
                alpha_to_coverage_enable: false,
                independent_blend_enable: false,
                render_targets: [blend_target; 8],
            })),
        },
        md::Record::State {
            id: id(24),
            state: md::StateObject::DepthStencil(md::DepthStencilDesc {
                depth_enable: true,
                depth_write_mask: 0,
                depth_func: 4,
                stencil_enable: true,
                stencil_read_mask: 0x3f,
                stencil_write_mask: 0x0f,
                front_face: stencil_op,
                back_face: stencil_op,
            }),
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SetShader {
                    stage: md::ShaderStage::Pixel,
                    shader: Some(id(10)),
                    class_instances: Vec::new(),
                },
                md::Command::SetConstantBufferRanges {
                    stage: md::ShaderStage::Pixel,
                    start_slot: 0,
                    buffers: vec![Some(id(1))],
                    first_constants: vec![2],
                    num_constants: vec![3],
                },
                md::Command::SetShaderResources {
                    stage: md::ShaderStage::Pixel,
                    start_slot: 1,
                    views: vec![Some(id(20))],
                },
                md::Command::SetSamplers {
                    stage: md::ShaderStage::Pixel,
                    start_slot: 2,
                    samplers: vec![Some(id(21))],
                },
                md::Command::SetRasterizerState(Some(id(22))),
                md::Command::SetBlendState {
                    state: Some(id(23)),
                    factor: [0.5, 0.25, 0.125, 1.0],
                    sample_mask: 0xf,
                },
                md::Command::SetDepthStencilState {
                    state: Some(id(24)),
                    stencil_ref: 9,
                },
                md::Command::SetViewports(vec![lampas_model::direct3d::Viewport {
                    top_left_x: 1.0,
                    top_left_y: 2.0,
                    width: 640.0,
                    height: 360.0,
                    min_depth: 0.25,
                    max_depth: 0.75,
                }]),
                md::Command::SetScissorRects(vec![lampas_model::direct3d::Rect {
                    left: 1,
                    top: 2,
                    right: 101,
                    bottom: 52,
                }]),
                md::Command::Draw {
                    vertex_count: 3,
                    start_vertex: 0,
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let draw = run_command(format!("draw {quoted_capture} 10"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    for expected in [
        "raster polygon=WIREFRAME cull=FRONT front=COUNTER_CLOCKWISE bias=5 biasClamp=1 slopeBias=2 depthClip=0 scissor=1 multisample=0 antialiasedLine=1 forcedSamples=0 conservative=0",
        "blend alphaToCoverage=0 independent=0 sampleMask=0xf targets=8",
        "blend-target 0 enabled=1 src=SRC_COLOR dst=ONE_MINUS_SRC_COLOR op=ADD srcAlpha=SRC_ALPHA dstAlpha=ONE_MINUS_SRC_ALPHA opAlpha=ADD writeMask=0x7 logicOp=off",
        "depth test=1 write=0 cmp=LESS_OR_EQUAL",
        "stencil test=1 read=0x3f write=0xf front=fail:KEEP,pass:KEEP,zfail:KEEP,cmp:ALWAYS back=fail:KEEP,pass:KEEP,zfail:KEEP,cmp:ALWAYS",
        "blend-factor 0.5 0.25 0.125 1",
        "stencil-ref 9",
        "viewport 0 1,2,640,360 depth=0.25,0.75",
        "scissor 0 1,2,100x50",
        "binding stage=ps kind=cbuffer set=0 binding=0 resource=1 offset=32 size=48 name=Frame range firstConstant=2 numConstants=3",
        "binding stage=ps kind=srv set=0 binding=1 resource=2 offset=0 name=albedoTexture view=#20 format=R8G8B8A8_UNORM dimension=4",
        "binding stage=ps kind=sampler set=0 binding=2 resource=- offset=0 name=linearSampler",
        "filter=0x15 address=CLAMP/CLAMP/CLAMP cmp=NEVER lod=0..16 aniso=16 bias=0",
    ] {
        assert!(
            draw.text.contains(expected),
            "missing {expected:?} in {}",
            draw.text
        );
    }

    let draw_json = run_command(format!("draw {quoted_capture} 10 --json"));
    assert_eq!(draw_json.code, 0, "{}", draw_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&draw_json.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["event"], 10);
    assert!(parsed["pipeline"].is_null());
    assert_eq!(parsed["stencil_ref"], 9);
    assert_eq!(
        parsed["blend_factor"],
        serde_json::json!([0.5, 0.25, 0.125, 1.0])
    );
    assert_eq!(parsed["rasterizer"]["fill"], "WIREFRAME");
    assert_eq!(parsed["rasterizer"]["cull"], "FRONT");
    assert_eq!(parsed["blend"]["targets"][0]["write_mask"], 7);
    assert_eq!(parsed["depth_stencil"]["depth_compare"], "LESS_OR_EQUAL");
    assert_eq!(parsed["bindings"][0]["kind"], "cbuffer");
    assert_eq!(parsed["bindings"][0]["resource"], 1);

    let constants = run_command(format!("constants {quoted_capture} 10 --json"));
    assert_eq!(constants.code, 0, "{}", constants.text);
    let parsed: serde_json::Value = serde_json::from_str(&constants.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["event"], 10);
    assert_eq!(parsed["bindings"][0]["kind"], "constantBuffer");
    assert_eq!(parsed["bindings"][0]["resource"], 1);
    assert!(parsed["bindings"][0]["values"].is_array());
}

#[test]
fn direct3d11_reports_class_linkage_instances_and_command_list_events() {
    let dir = TempDir::new("linkage");
    let capture = dir.path().join("linkage.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        md::Record::ClassLinkage { id: id(10) },
        md::Record::ClassInstance {
            id: id(11),
            linkage: id(10),
            desc: md::ClassInstanceDesc::Named {
                name: "Material".to_owned(),
                index: 0,
            },
        },
        md::Record::Shader {
            id: id(6),
            shader: md::Shader {
                stage: md::ShaderStage::Vertex,
                bytecode: vec![1, 2],
                stream_output: None,
                class_linkage: Some(id(10)),
            },
        },
        md::Record::Shader {
            id: id(7),
            shader: md::Shader {
                stage: md::ShaderStage::Pixel,
                bytecode: vec![3],
                stream_output: None,
                class_linkage: None,
            },
        },
        md::Record::CommandList {
            id: id(20),
            list: md::CommandList {
                origin: 0,
                restore_state: false,
                commands: vec![md::Command::Draw {
                    vertex_count: 4,
                    start_vertex: 0,
                }],
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SetShader {
                    stage: md::ShaderStage::Vertex,
                    shader: Some(id(6)),
                    class_instances: vec![Some(id(11))],
                },
                md::Command::SetShader {
                    stage: md::ShaderStage::Pixel,
                    shader: Some(id(7)),
                    class_instances: Vec::new(),
                },
                md::Command::Draw {
                    vertex_count: 3,
                    start_vertex: 0,
                },
                md::Command::ExecuteCommandList {
                    list: id(20),
                    restore_state: false,
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);
    let summary = run_command(format!("summary {quoted_capture}"));
    assert_eq!(summary.code, 0, "{}", summary.text);
    assert!(summary.text.contains("classLinkages 1"), "{}", summary.text);
    assert!(
        summary.text.contains("classInstances 1"),
        "{}",
        summary.text
    );
    let validate = run_command(format!("validate {quoted_capture}"));
    assert_eq!(validate.code, 0, "{}", validate.text);
    assert!(validate.text.contains("classLinkages 1"));
    assert!(validate.text.contains("classInstances 1"));
    let pipelines = run_command(format!("pipelines {quoted_capture}"));
    assert_eq!(pipelines.code, 0, "{}", pipelines.text);
    for expected in [
        "10 class-linkage",
        "11 class-instance linkage=10 name=Material index=0",
        "6 shader stage=vs bytes=2 linkage=10",
    ] {
        assert!(
            pipelines.text.contains(expected),
            "missing {expected:?} in {}",
            pipelines.text
        );
    }
    let draw = run_command(format!("draw {quoted_capture} 3"));
    assert_eq!(draw.code, 0, "{}", draw.text);
    assert!(
        draw.text.contains(
            "binding stage=vs kind=class-instance set=0 binding=0 resource=- offset=0 name=Material instance=#11 linkage=#10 named-index=0"
        ),
        "{}",
        draw.text
    );
    let events = run_command(format!("events {quoted_capture}"));
    assert_eq!(events.code, 0, "{}", events.text);
    assert!(
        events.text.contains("vs #6 classInstances 1"),
        "{}",
        events.text
    );
    let draws = run_command(format!("events {quoted_capture} --draws"));
    assert_eq!(draws.code, 0, "{}", draws.text);
    assert!(
        draws.text.contains("event 3 draw vertices 3"),
        "{}",
        draws.text
    );
    assert!(
        draws
            .text
            .contains("event 4 execute-command-list #20 restore false"),
        "{}",
        draws.text
    );
    assert!(draws.text.contains("events 2"), "{}", draws.text);
    let calls = run_command(format!("events {quoted_capture} --calls"));
    assert_eq!(calls.code, 0, "{}", calls.text);
    assert!(
        calls
            .text
            .contains("4 q0 0 execute-command-list #20 restore false"),
        "{}",
        calls.text
    );
    assert!(
        calls.text.contains("4 q0 1 draw vertices 4 first 0"),
        "{}",
        calls.text
    );
}

#[test]
fn direct3d11_rejects_class_instances_with_missing_linkage() {
    let dir = TempDir::new("missing-linkage");
    let capture = dir.path().join("missing.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::ClassInstance {
            id: id(11),
            linkage: id(10),
            desc: md::ClassInstanceDesc::Named {
                name: "Material".to_owned(),
                index: 0,
            },
        },
    ];
    d3d11::write(&capture, &records).unwrap();
    let error = d3d11::Capture::load(&capture, Verification::Complete).unwrap_err();
    assert!(error.to_string().contains("class linkage 10"), "{error}");
}

#[test]
fn direct3d11_texel_decodes_slices_arrays_and_multisample_points() {
    let dir = TempDir::new("texel");
    let capture = dir.path().join("capture.lcap");
    write_capture(&capture);
    let path = quoted(&capture);

    let slice = run_command(format!(
        "texel {path} --resource 1 --x 1 --y 0 --slice 1 --json"
    ));
    assert_eq!(slice.code, 0, "{}", slice.text);
    let parsed: serde_json::Value = serde_json::from_str(&slice.text).unwrap();
    assert_eq!(parsed["resource"], 1);
    assert_eq!(parsed["kind"], "texture3d");
    assert_eq!(parsed["name"], "volume");
    assert_eq!(parsed["extent"], serde_json::json!([2, 2, 1]));
    assert_eq!(parsed["selection"]["depth_slice"], 1);
    assert_eq!(parsed["samples"][0]["bytes"], "14151617");

    let line = run_command(format!("texel {path} --resource 3 --x 1 --y 0"));
    assert_eq!(line.code, 0, "{}", line.text);
    assert!(line.text.contains("texture1d"), "{}", line.text);
    assert!(
        line.text
            .contains("sample x=1 y=0 channels=4 value=(0.02,0.02,0.03,0.03) bytes=05060708"),
        "{}",
        line.text
    );

    let sample = run_command(format!(
        "texel {path} --resource 2 --sample 2 --x 0 --y 0 --json"
    ));
    assert_eq!(sample.code, 0, "{}", sample.text);
    let parsed: serde_json::Value = serde_json::from_str(&sample.text).unwrap();
    assert_eq!(parsed["kind"], "texture2d");
    assert_eq!(parsed["selection"]["sample"], 2);
    assert_eq!(parsed["samples"][0]["bytes"], "033020ff");

    let missing_sample = run_command(format!("texel {path} --resource 3 --sample 1 --x 0 --y 0"));
    assert_eq!(missing_sample.code, 1, "{}", missing_sample.text);
    assert!(
        missing_sample.text.contains("has no captured sample 1"),
        "{}",
        missing_sample.text
    );
}

fn write_d3d11_identity_capture(path: &Path, base: u32, viewport_width: f32) {
    let object = |offset: u32| id(base + offset);
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: object(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 36,
                    usage: 0,
                    bind_flags: 1,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: object(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 6,
                    usage: 0,
                    bind_flags: 2,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: object(4),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 4,
                    height: 4,
                    mip_levels: 1,
                    array_size: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 32,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::View {
            id: object(5),
            view: md::View {
                resource: object(4),
                kind: md::ViewKind::RenderTarget,
                desc: md::ViewDesc::default(),
            },
        },
        md::Record::Shader {
            id: object(6),
            shader: md::Shader {
                stage: md::ShaderStage::Vertex,
                bytecode: vec![1, 2],
                stream_output: None,
                class_linkage: None,
            },
        },
        md::Record::Shader {
            id: object(7),
            shader: md::Shader {
                stage: md::ShaderStage::Pixel,
                bytecode: vec![3],
                stream_output: None,
                class_linkage: None,
            },
        },
        md::Record::InputLayout {
            id: object(8),
            layout: md::InputLayout {
                elements: vec![md::InputElement {
                    semantic_name: "POSITION".to_owned(),
                    semantic_index: 0,
                    format: 6,
                    input_slot: 0,
                    aligned_byte_offset: 0,
                    input_slot_class: 0,
                    instance_data_step_rate: 0,
                }],
                shader_bytecode: vec![1, 2],
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SetInputLayout(Some(object(8))),
                md::Command::SetVertexBuffers {
                    start_slot: 0,
                    slots: vec![Some(md::VertexBufferSlot {
                        resource: object(1),
                        offset: 0,
                        stride: 12,
                    })],
                },
                md::Command::SetIndexBuffer {
                    resource: Some(object(2)),
                    format: 57,
                    offset: 0,
                },
                md::Command::SetPrimitiveTopology(4),
                md::Command::SetShader {
                    stage: md::ShaderStage::Vertex,
                    shader: Some(object(6)),
                    class_instances: Vec::new(),
                },
                md::Command::SetShader {
                    stage: md::ShaderStage::Pixel,
                    shader: Some(object(7)),
                    class_instances: Vec::new(),
                },
                md::Command::SetRenderTargets {
                    render_targets: vec![Some(object(5))],
                    depth_stencil: None,
                },
                md::Command::SetViewports(vec![lampas_model::direct3d::Viewport {
                    top_left_x: 0.0,
                    top_left_y: 0.0,
                    width: viewport_width,
                    height: 4.0,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }]),
                md::Command::DrawIndexed {
                    index_count: 3,
                    start_index: 0,
                    base_vertex: 0,
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_state_diff_normalizes_independent_capture_identity() {
    let dir = TempDir::new("state-diff-identity");
    let left = dir.path().join("left.lcap");
    let right = dir.path().join("right.lcap");
    let different = dir.path().join("different.lcap");
    write_d3d11_identity_capture(&left, 0, 4.0);
    write_d3d11_identity_capture(&right, 100, 4.0);
    write_d3d11_identity_capture(&different, 0, 8.0);
    let left_path = quoted(&left);
    let right_path = quoted(&right);
    let different_path = quoted(&different);

    let identical = run_command(format!(
        "state-diff {left_path} 9 9 --right-capture {right_path} --json"
    ));
    assert_eq!(identical.code, 0, "{}", identical.text);
    let parsed: serde_json::Value = serde_json::from_str(&identical.text).unwrap();
    assert_eq!(parsed["identical"], true, "{}", identical.text);

    let changed = run_command(format!(
        "state-diff {left_path} 9 9 --right-capture {different_path}"
    ));
    assert_eq!(changed.code, 0, "{}", changed.text);
    assert!(
        changed.text.starts_with("state-diff identical=0"),
        "{}",
        changed.text
    );
    assert!(
        changed
            .text
            .contains("difference category=state field=viewport_rects[0].width left=4 right=8"),
        "{}",
        changed.text
    );
}

#[test]
fn direct3d11_state_diff_reports_state_differences_and_exit_codes() {
    let dir = TempDir::new("state-diff");
    let capture = dir.path().join("capture.lcap");
    let viewport = |width| lampas_model::direct3d::Viewport {
        top_left_x: 0.0,
        top_left_y: 0.0,
        width,
        height: 4.0,
        min_depth: 0.0,
        max_depth: 1.0,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SetViewports(vec![viewport(4.0)]),
                md::Command::Draw {
                    vertex_count: 3,
                    start_vertex: 0,
                },
                md::Command::SetViewports(vec![viewport(8.0)]),
                md::Command::SetBlendState {
                    state: None,
                    factor: [0.5, 0.25, 0.125, 1.0],
                    sample_mask: 0xff,
                },
                md::Command::Draw {
                    vertex_count: 3,
                    start_vertex: 0,
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);

    let identical = run_command(format!("state-diff {quoted_capture} 2 2"));
    assert_eq!(identical.code, 0, "{}", identical.text);
    assert!(
        identical.text.starts_with("state-diff identical=1"),
        "{}",
        identical.text
    );

    let different = run_command(format!("state-diff {quoted_capture} 2 5"));
    assert_eq!(different.code, 0, "{}", different.text);
    assert!(
        different.text.starts_with(
            "state-diff identical=0 left-frame=1 left-event=2 right-frame=1 right-event=5"
        ),
        "{}",
        different.text
    );
    assert!(
        different
            .text
            .contains("difference category=state field=viewport_rects[0].width left=4 right=8"),
        "{}",
        different.text
    );
    assert!(
        different.text.contains(
            "difference category=state field=blend_factor left=none right=(0.5,0.25,0.12,1)"
        ),
        "{}",
        different.text
    );

    let json = run_command(format!("state-diff {quoted_capture} 2 5 --json"));
    assert_eq!(json.code, 0, "{}", json.text);
    let parsed: serde_json::Value = serde_json::from_str(&json.text).unwrap();
    assert_eq!(parsed["identical"], false);
    assert_eq!(parsed["left_event"], 2);
    assert_eq!(parsed["right_event"], 5);
    assert!(parsed["counts"]["state"].as_u64().unwrap() >= 2);

    let failed = run_command(format!(
        "state-diff {quoted_capture} 2 5 --fail-on-difference"
    ));
    assert_eq!(failed.code, 3, "{}", failed.text);
    assert!(failed.text.contains("the events differ"), "{}", failed.text);
    assert!(
        failed.text.contains("state-diff identical=0"),
        "{}",
        failed.text
    );

    let cross = run_command(format!(
        "state-diff {quoted_capture} 5 5 --right-capture {quoted_capture}"
    ));
    assert_eq!(cross.code, 0, "{}", cross.text);
    assert!(
        cross.text.starts_with("state-diff identical=1"),
        "{}",
        cross.text
    );

    let bad_category = run_command(format!("state-diff {quoted_capture} 2 5 --category bogus"));
    assert_eq!(bad_category.code, 1, "{}", bad_category.text);
    assert!(
        bad_category.text.contains("unknown state-diff category"),
        "{}",
        bad_category.text
    );
    let binding_only = run_command(format!(
        "state-diff {quoted_capture} 2 5 --category binding"
    ));
    assert_eq!(binding_only.code, 0, "{}", binding_only.text);
    assert!(
        binding_only.text.starts_with("state-diff identical=1"),
        "{}",
        binding_only.text
    );
    let state_only = run_command(format!("state-diff {quoted_capture} 2 5 --category state"));
    assert_eq!(state_only.code, 0, "{}", state_only.text);
    assert!(
        state_only.text.starts_with("state-diff identical=0"),
        "{}",
        state_only.text
    );
    let missing = run_command(format!("state-diff {quoted_capture} 2 99"));
    assert_eq!(missing.code, 1, "{}", missing.text);
    assert!(missing.text.contains("has no event 99"), "{}", missing.text);
}
