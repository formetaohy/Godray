use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::ObjectId;
use lampas_direct3d::d3d11;
use lampas_direct3d::file as direct3d_file;
use lampas_model::ContentStage;
use lampas_model::direct3d as md3;
use lampas_model::direct3d11 as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-buffer-{name}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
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

fn run_command(line: String) -> Reply {
    let mut input = line;
    input.push('\n');
    let mut output = Vec::new();
    run_session(Cursor::new(input.into_bytes()), &mut output, false).unwrap();
    let text = String::from_utf8(output).unwrap();
    let prefix = format!("{END_SENTINEL} ");
    let start = text.find(&prefix).expect("missing sentinel");
    let end = text[start + prefix.len()..]
        .find('\n')
        .map(|offset| start + prefix.len() + offset)
        .unwrap_or(text.len());
    let code = text[start + prefix.len()..end].trim().parse().unwrap();
    Reply {
        text: text[..start].to_owned(),
        code,
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn float_bytes(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn write_capture(path: &Path) {
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 32,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 8,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 32,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 8,
                }),
                initial: None,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![md::Command::CopyResource {
                destination: id(1),
                source: id(2),
            }],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: float_bytes(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]),
        },
        md::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            data: float_bytes(&[10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0]),
        },
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_cli_buffer_view_decodes_rows_pages_and_exports() {
    let directory = TempDir::new("view");
    let capture = directory.path().join("capture.lcap");
    write_capture(&capture);
    let path = quoted(&capture);

    let end = run_command(format!("buffer {path} --resource 1 --format f32x2 --json"));
    assert_eq!(end.code, 0, "{}", end.text);
    let parsed: serde_json::Value = serde_json::from_str(&end.text).unwrap();
    assert_eq!(parsed["frame"], 1);
    assert_eq!(parsed["resource"], 1);
    assert_eq!(parsed["kind"], "buffer");
    assert_eq!(parsed["name"], "");
    assert_eq!(parsed["stage"], "end");
    assert!(parsed["event"].is_null());
    assert_eq!(parsed["content_bytes"], 32);
    assert_eq!(parsed["offset"], 0);
    assert_eq!(parsed["stride"], 8);
    assert_eq!(parsed["layout"], "floatx2");
    assert_eq!(parsed["layout_source"], "format=f32x2");
    assert_eq!(parsed["selected"], 4);
    assert_eq!(parsed["first"], 0);
    assert_eq!(parsed["shown"], 4);
    assert!(parsed["page"].is_null());
    assert_eq!(parsed["columns"], serde_json::json!(["x", "y"]));
    assert_eq!(parsed["rows"][0]["index"], 0);
    assert_eq!(parsed["rows"][0]["offset"], 0);
    assert_eq!(parsed["rows"][0]["values"], serde_json::json!([10.0, 20.0]));
    assert_eq!(parsed["rows"][3]["index"], 3);
    assert_eq!(parsed["rows"][3]["offset"], 24);
    assert_eq!(parsed["rows"][3]["values"], serde_json::json!([70.0, 80.0]));

    let start = run_command(format!(
        "buffer {path} --resource 1 --stage start --format float2 --json"
    ));
    assert_eq!(start.code, 0, "{}", start.text);
    let parsed: serde_json::Value = serde_json::from_str(&start.text).unwrap();
    assert_eq!(parsed["stage"], "start");
    assert_eq!(parsed["layout_source"], "format=float2");
    assert_eq!(parsed["rows"][0]["values"], serde_json::json!([1.0, 2.0]));
    assert_eq!(parsed["rows"][3]["values"], serde_json::json!([7.0, 8.0]));

    let text = run_command(format!(
        "buffer {path} --resource 1 --format f32x2 --stage start --offset 8 --count 2 --first 1 --limit 1"
    ));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(text.text.contains("buffer frame=1 resource=1 kind=buffer name=- stage=start event=- bytes=32 offset=8 stride=8 layout=floatx2 source=format=f32x2 selected=2 first=1 shown=1"), "{}", text.text);
    assert!(
        text.text.contains("columns index offset x y"),
        "{}",
        text.text
    );
    assert!(text.text.contains("1 16 5.0 6.0"), "{}", text.text);

    let page = run_command(format!(
        "buffer {path} --resource 1 --format f32x2 --page 1 --page-size 2 --json"
    ));
    assert_eq!(page.code, 0, "{}", page.text);
    let parsed: serde_json::Value = serde_json::from_str(&page.text).unwrap();
    assert_eq!(parsed["page"], 1);
    assert_eq!(parsed["page_size"], 2);
    assert_eq!(parsed["first"], 2);
    assert_eq!(parsed["shown"], 2);
    assert_eq!(parsed["rows"][0]["index"], 2);
    assert_eq!(parsed["rows"][0]["values"], serde_json::json!([50.0, 60.0]));
    assert_eq!(parsed["rows"][1]["values"], serde_json::json!([70.0, 80.0]));

    let matrix = run_command(format!(
        "buffer {path} --resource 1 --format f32x2x2 --row-major --count 1 --json"
    ));
    assert_eq!(matrix.code, 0, "{}", matrix.text);
    let parsed: serde_json::Value = serde_json::from_str(&matrix.text).unwrap();
    assert_eq!(parsed["layout"], "floatx2x2");
    assert_eq!(parsed["layout_source"], "format=f32x2x2 rowMajor=true");
    assert_eq!(
        parsed["rows"][0]["values"],
        serde_json::json!([[10.0, 20.0], [30.0, 40.0]])
    );
    assert_eq!(
        parsed["columns"],
        serde_json::json!(["value[0][0]", "value[0][1]", "value[1][0]", "value[1][1]"])
    );

    let csv_path = directory.path().join("rows.csv");
    let csv = run_command(format!(
        "buffer {path} --resource 1 --format f32x2 --stage start --out {}",
        quoted(&csv_path)
    ));
    assert_eq!(csv.code, 0, "{}", csv.text);
    assert!(csv.text.contains("format=csv"), "{}", csv.text);
    let csv_text = std::fs::read_to_string(&csv_path).unwrap();
    assert_eq!(
        csv_text,
        "index,offset,x,y\n0,0,1.0,2.0\n1,8,3.0,4.0\n2,16,5.0,6.0\n3,24,7.0,8.0\n"
    );
    let exists = run_command(format!(
        "buffer {path} --resource 1 --format f32x2 --out {}",
        quoted(&csv_path)
    ));
    assert_eq!(exists.code, 1);
    assert!(exists.text.contains("exists"), "{}", exists.text);

    let json_path = directory.path().join("rows.json");
    let json_export = run_command(format!(
        "buffer {path} --resource 1 --format f32x2 --page 0 --page-size 1 --out {} --force",
        quoted(&json_path)
    ));
    assert_eq!(json_export.code, 0, "{}", json_export.text);
    assert!(
        json_export.text.contains("format=json"),
        "{}",
        json_export.text
    );
    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(parsed["shown"], 1);
    assert_eq!(parsed["rows"][0]["values"], serde_json::json!([10.0, 20.0]));

    let bad_format = run_command(format!("buffer {path} --resource 1 --format f32x9"));
    assert_eq!(bad_format.code, 1);
    assert!(
        bad_format.text.contains("buffer format"),
        "{}",
        bad_format.text
    );
    let missing_layout = run_command(format!("buffer {path} --resource 1"));
    assert_eq!(missing_layout.code, 1);
    assert!(
        missing_layout
            .text
            .contains("needs --format or --shader/--binding"),
        "{}",
        missing_layout.text
    );
    let row_major = run_command(format!(
        "buffer {path} --resource 1 --row-major --format f32x2"
    ));
    assert_eq!(row_major.code, 0, "{}", row_major.text);
    let outside = run_command(format!(
        "buffer {path} --resource 1 --format f32x2 --offset 64"
    ));
    assert_eq!(outside.code, 1);
    assert!(outside.text.contains("beyond content"), "{}", outside.text);
    let page_out = run_command(format!(
        "buffer {path} --resource 1 --format f32x2 --page 9 --page-size 2"
    ));
    assert_eq!(page_out.code, 1);
    assert!(
        page_out.text.contains("beyond selected row count"),
        "{}",
        page_out.text
    );
    let invalid_out = run_command(format!(
        "buffer {path} --resource 1 --format f32x2 --out {}",
        quoted(&directory.path().join("rows.txt"))
    ));
    assert_eq!(invalid_out.code, 1);
    assert!(
        invalid_out.text.contains("unsupported buffer export"),
        "{}",
        invalid_out.text
    );
    let missing = run_command(format!("buffer {path} --resource 99 --format f32x2"));
    assert_eq!(missing.code, 1);
    assert!(missing.text.contains("99"), "{}", missing.text);
}

#[test]
fn direct3d11_cli_buffer_view_uses_shader_reflection_layout() {
    let directory = TempDir::new("reflection");
    let capture = directory.path().join("capture.lcap");
    let bytecode = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/lampas-shader/tests/fixtures/dxbc_matrix_probe.cso"),
    )
    .unwrap();
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 208,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Shader {
            id: id(5),
            shader: md::Shader {
                stage: md::ShaderStage::Pixel,
                bytecode,
                stream_output: None,
                class_linkage: None,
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
            stage: ContentStage::Start,
            resource: id(1),
            data: vec![0; 208],
        },
    ];
    d3d11::write(&capture, &records).unwrap();
    let path = quoted(&capture);
    let reply = run_command(format!(
        "buffer {path} --resource 1 --stage start --shader 5 --binding cb0 --count 1 --json"
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    let parsed: serde_json::Value = serde_json::from_str(&reply.text).unwrap();
    assert_eq!(parsed["layout"], "cb0");
    assert!(
        parsed["layout_source"]
            .as_str()
            .unwrap()
            .contains("shader=shader:5 binding=0:0 name=cb0"),
        "{}",
        parsed["layout_source"]
    );
    assert_eq!(parsed["stride"], 208);
    assert_eq!(parsed["selected"], 1);
    assert_eq!(parsed["columns"][0], "cb0[0][0][0]");
    assert_eq!(
        parsed["rows"][0]["values"]["cb0[0]"],
        serde_json::json!([
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0]
        ])
    );
    let inferred = run_command(format!(
        "buffer {path} --resource 1 --stage start --shader 5 --count 1 --json"
    ));
    assert_eq!(inferred.code, 0, "{}", inferred.text);
    let parsed: serde_json::Value = serde_json::from_str(&inferred.text).unwrap();
    assert_eq!(parsed["layout"], "cb0");
    let unknown = run_command(format!(
        "buffer {path} --resource 1 --stage start --shader 5 --binding missing"
    ));
    assert_eq!(unknown.code, 1);
    assert!(
        unknown.text.contains("no buffer binding matches"),
        "{}",
        unknown.text
    );
}

fn particle_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    for (pos, age, flags, weights) in [
        ([1.0f32, 2.0, 3.0], 4.5f32, 7u32, [11u32, 12]),
        ([5.0, 6.0, 7.0], 8.5, 9, [13, 14]),
    ] {
        for value in pos {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&age.to_le_bytes());
        bytes.extend_from_slice(&flags.to_le_bytes());
        for weight in weights {
            bytes.extend_from_slice(&weight.to_le_bytes());
        }
    }
    bytes
}

#[test]
fn direct3d11_cli_buffer_view_uses_structured_buffer_reflection_layout() {
    let directory = TempDir::new("structured");
    let capture = directory.path().join("capture.lcap");
    let bytecode = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/lampas-shader/tests/fixtures/structured_cs51.cso"),
    )
    .unwrap();
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 56,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 28,
                }),
                initial: None,
            },
        },
        md::Record::Shader {
            id: id(5),
            shader: md::Shader {
                stage: md::ShaderStage::Compute,
                bytecode,
                stream_output: None,
                class_linkage: None,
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
            stage: ContentStage::Start,
            resource: id(1),
            data: particle_bytes(),
        },
    ];
    d3d11::write(&capture, &records).unwrap();
    let path = quoted(&capture);
    let reflection = run_command(format!("reflection {path}"));
    assert_eq!(reflection.code, 0, "{}", reflection.text);
    assert!(
        reflection.text.contains(
            "binding shader:5 kind=\"storage buffer\" set=1 binding=0 array=scalar name=results size=28"
        ),
        "{}",
        reflection.text
    );
    assert!(
        reflection
            .text
            .contains("layout shader:5 binding=1:0 path=pos offset=0 size=12 type=floatx3"),
        "{}",
        reflection.text
    );
    assert!(
        reflection
            .text
            .contains("layout shader:5 binding=1:0 path=flags offset=16 size=4 type=uint"),
        "{}",
        reflection.text
    );
    assert!(
        reflection.text.contains(
            "layout shader:5 binding=1:0 path=weights offset=20 size=8 type=uint[2] stride=4"
        ),
        "{}",
        reflection.text
    );
    assert!(
        !reflection.text.contains("kind=\"uniform buffer\""),
        "{}",
        reflection.text
    );
    let reply = run_command(format!(
        "buffer {path} --resource 1 --stage start --shader 5 --binding results --json"
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    let parsed: serde_json::Value = serde_json::from_str(&reply.text).unwrap();
    assert_eq!(parsed["layout"], "Particle");
    assert_eq!(parsed["stride"], 28);
    assert_eq!(parsed["selected"], 2);
    assert_eq!(parsed["shown"], 2);
    assert_eq!(
        parsed["layout_source"].as_str().unwrap(),
        "shader=shader:5 binding=1:0 name=results type=Particle"
    );
    assert_eq!(
        parsed["rows"][0]["values"],
        serde_json::json!({
            "pos": [1.0, 2.0, 3.0],
            "age": 4.5,
            "flags": 7,
            "weights": [11, 12]
        })
    );
    assert_eq!(
        parsed["rows"][1]["values"],
        serde_json::json!({
            "pos": [5.0, 6.0, 7.0],
            "age": 8.5,
            "flags": 9,
            "weights": [13, 14]
        })
    );
    assert_eq!(
        parsed["columns"],
        serde_json::json!([
            "pos.x",
            "pos.y",
            "pos.z",
            "age",
            "flags",
            "weights[0]",
            "weights[1]"
        ])
    );
}

#[test]
fn direct3d12_cli_buffer_view_uses_structured_buffer_reflection_layout() {
    let directory = TempDir::new("structured12");
    let capture = directory.path().join("capture.lcap");
    let bytecode = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/lampas-shader/tests/fixtures/structured_cs66.dxil"),
    )
    .unwrap();
    let records = vec![
        md3::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md3::Record::CaptureInfo(md3::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md3::Record::Resource {
            id: id(1),
            created: 1,
            resource: md3::ResourceDesc {
                name: "results".to_owned(),
                heap: md3::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md3::ResourceKind::Buffer { size: 56 },
                placement: md3::ResourcePlacement::Committed,
            },
        },
        md3::Record::Pipeline {
            id: id(10),
            pipeline: md3::PipelineDesc::Compute(Box::new(md3::ComputePipeline {
                root_signature: None,
                cs: bytecode,
                node_mask: 0,
                cached_pso: Vec::new(),
                flags: 0,
            })),
        },
        md3::Record::Queue {
            id: id(40),
            queue: md3::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md3::Record::FrameBegin(1),
        md3::Record::Submission {
            frame: 1,
            submission: md3::Submission::Execute {
                queue: id(40),
                commands: Vec::new(),
            },
        },
        md3::Record::FrameEnd(1),
        md3::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: particle_bytes(),
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let path = quoted(&capture);
    let reflection = run_command(format!("reflection {path}"));
    assert_eq!(reflection.code, 0, "{}", reflection.text);
    assert!(
        reflection.text.contains(
            "binding pipeline:10:cs kind=\"storage buffer\" set=1 binding=0 array=scalar name=results size=28"
        ),
        "{}",
        reflection.text
    );
    assert!(
        reflection.text.contains(
            "layout pipeline:10:cs binding=1:0 path=member0 offset=0 size=12 type=floatx3"
        ),
        "{}",
        reflection.text
    );
    assert!(
        reflection.text.contains(
            "layout pipeline:10:cs binding=1:0 path=member3 offset=20 size=8 type=uint[2] stride=4"
        ),
        "{}",
        reflection.text
    );
    assert!(
        reflection.text.contains("inferred=1"),
        "{}",
        reflection.text
    );
    let reply = run_command(format!(
        "buffer {path} --resource 1 --stage start --shader pipeline:10:cs --binding results --json"
    ));
    assert_eq!(reply.code, 0, "{}", reply.text);
    let parsed: serde_json::Value = serde_json::from_str(&reply.text).unwrap();
    assert_eq!(parsed["layout"], "Particle");
    assert_eq!(parsed["stride"], 28);
    assert_eq!(parsed["selected"], 2);
    assert_eq!(
        parsed["layout_source"].as_str().unwrap(),
        "shader=pipeline:10:cs binding=1:0 name=results type=Particle"
    );
    assert_eq!(
        parsed["rows"][0]["values"],
        serde_json::json!({
            "member0": [1.0, 2.0, 3.0],
            "member1": 4.5,
            "member2": 7,
            "member3": [11, 12]
        })
    );
    assert_eq!(
        parsed["rows"][1]["values"],
        serde_json::json!({
            "member0": [5.0, 6.0, 7.0],
            "member1": 8.5,
            "member2": 9,
            "member3": [13, 14]
        })
    );
}
