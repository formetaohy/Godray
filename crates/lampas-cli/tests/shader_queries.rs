use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::ObjectId;
use lampas_direct3d::d3d11;
use lampas_direct3d::file as direct3d_file;
use lampas_format::{ChunkSpool, Section, SectionKind, SpoolTarget};
use lampas_metal::file as metal_file;
use lampas_model::direct3d as md3;
use lampas_model::direct3d11 as md11;
use lampas_model::metal as md_metal;
use lampas_model::vulkan::{
    Object as VulkanObject, SHADER_CODE_TYPE_SPIRV, Shader as VulkanShader, ShaderObject,
};
use lampas_model::{ContentStage, Record as VulkanRecord};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-shader-queries-{name}-{}-{sequence}",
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

fn run_command(line: String) -> Reply {
    let mut input = line;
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
    assert_eq!(replies.len(), 1, "{text}");
    replies.remove(0)
}

fn assert_success(reply: &Reply, expected: &str) {
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(
        reply.text.contains(expected),
        "missing {expected:?} in {}",
        reply.text
    );
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn params_data() -> Vec<u8> {
    let mut bytes = vec![0u8; 32];
    bytes[0..4].copy_from_slice(&2.5f32.to_le_bytes());
    for (index, value) in [1.0f32, 2.0, 3.0, 4.0].into_iter().enumerate() {
        let offset = 16 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

struct Rdef(Vec<u8>);

impl Rdef {
    fn new() -> Self {
        Self(vec![0u8; 60])
    }

    fn put_u32(&mut self, offset: usize, value: u32) {
        if self.0.len() < offset + 4 {
            self.0.resize(offset + 4, 0);
        }
        self.0[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn push_u32(&mut self, value: u32) -> usize {
        let offset = self.0.len();
        self.put_u32(offset, value);
        offset
    }

    fn string(&mut self, text: &str) -> u32 {
        let offset = self.0.len();
        self.0.extend_from_slice(text.as_bytes());
        self.0.push(0);
        offset as u32
    }

    fn align4(&mut self) {
        while !self.0.len().is_multiple_of(4) {
            self.0.push(0);
        }
    }

    fn type_record(
        &mut self,
        class: u16,
        var_type: u16,
        rows: u16,
        columns: u16,
        elements: u16,
        name_offset: u32,
    ) -> u32 {
        let offset = self.0.len();
        self.push_u32(u32::from(class) | (u32::from(var_type) << 16));
        self.push_u32(u32::from(rows) | (u32::from(columns) << 16));
        self.push_u32(u32::from(elements));
        self.push_u32(0);
        for _ in 0..4 {
            self.push_u32(0);
        }
        self.push_u32(name_offset);
        offset as u32
    }
}

fn dxbc_with_rdef(program_type: u32) -> Vec<u8> {
    let mut rdef = Rdef::new();
    rdef.put_u32(0, 1);
    rdef.put_u32(8, 1);
    rdef.put_u32(16, (program_type << 16) | 0x0500);
    rdef.0[28..32].copy_from_slice(b"RD11");
    rdef.put_u32(36, 24);
    rdef.put_u32(40, 32);
    rdef.put_u32(44, 40);
    rdef.put_u32(48, 36);
    rdef.put_u32(52, 12);
    let factor = rdef.string("factor");
    let tint = rdef.string("tint");
    let params = rdef.string("Params");
    let float_name = rdef.string("float");
    let float4_name = rdef.string("float4");
    rdef.align4();

    let bind_offset = rdef.0.len();
    rdef.put_u32(12, bind_offset as u32);
    rdef.push_u32(params);
    rdef.push_u32(0);
    rdef.push_u32(0);
    rdef.push_u32(0);
    rdef.push_u32(0);
    rdef.push_u32(0);
    rdef.push_u32(1);
    rdef.push_u32(0);

    let cb_offset = rdef.0.len();
    rdef.put_u32(4, cb_offset as u32);
    rdef.push_u32(params);
    rdef.push_u32(2);
    rdef.push_u32((cb_offset + 24) as u32);
    rdef.push_u32(32);
    rdef.push_u32(0);
    rdef.push_u32(0);

    let mut slots = Vec::new();
    for (name, start, size) in [(factor, 0u32, 4u32), (tint, 16, 16)] {
        rdef.push_u32(name);
        rdef.push_u32(start);
        rdef.push_u32(size);
        rdef.push_u32(2);
        slots.push(rdef.0.len());
        rdef.push_u32(0);
        for _ in 0..5 {
            rdef.push_u32(0);
        }
    }
    let scalar = rdef.type_record(0, 3, 1, 1, 0, float_name);
    let vector = rdef.type_record(1, 3, 1, 4, 0, float4_name);
    rdef.put_u32(slots[0], scalar);
    rdef.put_u32(slots[1], vector);
    rdef.align4();

    let chunk_offset = 36usize;
    let mut code = vec![0u8; chunk_offset + 8 + rdef.0.len()];
    code[..4].copy_from_slice(b"DXBC");
    code[28..32].copy_from_slice(&1u32.to_le_bytes());
    code[32..36].copy_from_slice(&(chunk_offset as u32).to_le_bytes());
    code[chunk_offset..chunk_offset + 4].copy_from_slice(b"RDEF");
    code[chunk_offset + 4..chunk_offset + 8].copy_from_slice(&(rdef.0.len() as u32).to_le_bytes());
    code[chunk_offset + 8..].copy_from_slice(&rdef.0);
    code
}

fn root_signature_blob() -> Vec<u8> {
    let words: [u32; 17] = [2, 1, 24, 0, 0, 0, 0, 0, 36, 1, 44, 2, 1, 0, 0, 0, 0];
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn pack_name(name: &str) -> Vec<u32> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn spirv_inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

fn spirv_words() -> Vec<u32> {
    const OP_NAME: u32 = 5;
    const OP_MEMBER_NAME: u32 = 6;
    const OP_MEMORY_MODEL: u32 = 14;
    const OP_ENTRY_POINT: u32 = 15;
    const OP_CAPABILITY: u32 = 17;
    const OP_TYPE_FLOAT: u32 = 22;
    const OP_TYPE_VECTOR: u32 = 23;
    const OP_TYPE_STRUCT: u32 = 30;
    const OP_TYPE_POINTER: u32 = 32;
    const OP_VARIABLE: u32 = 59;
    const OP_DECORATE: u32 = 71;
    const OP_MEMBER_DECORATE: u32 = 72;
    const DECORATION_BINDING: u32 = 33;
    const DECORATION_DESCRIPTOR_SET: u32 = 34;
    const DECORATION_OFFSET: u32 = 35;
    const STORAGE_UNIFORM: u32 = 2;
    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 100, 0];
    words.extend(spirv_inst(OP_CAPABILITY, &[1]));
    words.extend(spirv_inst(OP_MEMORY_MODEL, &[0, 1]));
    let mut entry = vec![4, 1];
    entry.extend(pack_name("main"));
    words.extend(spirv_inst(OP_ENTRY_POINT, &entry));
    let mut name = vec![1];
    name.extend(pack_name("main"));
    words.extend(spirv_inst(OP_NAME, &name));
    let mut name = vec![15];
    name.extend(pack_name("Params"));
    words.extend(spirv_inst(OP_NAME, &name));
    let mut name = vec![17];
    name.extend(pack_name("params"));
    words.extend(spirv_inst(OP_NAME, &name));
    let mut member_name = vec![15, 0];
    member_name.extend(pack_name("factor"));
    words.extend(spirv_inst(OP_MEMBER_NAME, &member_name));
    let mut member_name = vec![15, 1];
    member_name.extend(pack_name("tint"));
    words.extend(spirv_inst(OP_MEMBER_NAME, &member_name));
    words.extend(spirv_inst(OP_TYPE_FLOAT, &[10, 32]));
    words.extend(spirv_inst(OP_TYPE_VECTOR, &[12, 10, 4]));
    words.extend(spirv_inst(OP_TYPE_STRUCT, &[15, 10, 12]));
    words.extend(spirv_inst(
        OP_MEMBER_DECORATE,
        &[15, 0, DECORATION_OFFSET, 0],
    ));
    words.extend(spirv_inst(
        OP_MEMBER_DECORATE,
        &[15, 1, DECORATION_OFFSET, 16],
    ));
    words.extend(spirv_inst(OP_TYPE_POINTER, &[16, STORAGE_UNIFORM, 15]));
    words.extend(spirv_inst(OP_VARIABLE, &[16, 17, STORAGE_UNIFORM]));
    words.extend(spirv_inst(OP_DECORATE, &[17, DECORATION_DESCRIPTOR_SET, 0]));
    words.extend(spirv_inst(OP_DECORATE, &[17, DECORATION_BINDING, 0]));
    words
}

fn write_vulkan_reflection_capture(path: &Path) {
    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let record = VulkanRecord::ObjectCreated {
        id: id(5),
        device: None,
        name: "shader".to_owned(),
        object: Box::new(VulkanObject::Shader(VulkanShader {
            code: spirv_words(),
        })),
    };
    objects
        .push(
            record.chunk_id(),
            record.category(),
            &record.encode().unwrap(),
        )
        .unwrap();
    let contents = ChunkSpool::new(&target);
    let recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    for record in [VulkanRecord::FrameBegin(1), VulkanRecord::FrameEnd(1)] {
        frames
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        path,
        lampas_core::GraphicsApi::Vulkan,
        &[
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            Section {
                kind: SectionKind::Contents,
                spool: &contents,
            },
            Section {
                kind: SectionKind::Recordings,
                spool: &recordings,
            },
            Section {
                kind: SectionKind::Frames,
                spool: &frames,
            },
        ],
    )
    .unwrap();
}

#[test]
fn vulkan_reflection_and_shader_search_cli() {
    let dir = TempDir::new("vulkan");
    let capture = dir.path().join("vulkan.lcap");
    write_vulkan_reflection_capture(&capture);
    let quoted_capture = quoted(&capture);

    let reflection = run_command(format!("reflection {quoted_capture}"));
    assert_success(&reflection, "shader shader:5 stage=fragment");
    assert_success(&reflection, "entry shader:5 stage=fragment name=main");
    assert_success(
        &reflection,
        "binding shader:5 kind=\"uniform buffer\" set=0 binding=0 array=scalar name=params size=32",
    );
    assert_success(
        &reflection,
        "layout shader:5 binding=0:0 path=factor offset=0 size=4 type=float",
    );
    assert_success(
        &reflection,
        "layout shader:5 binding=0:0 path=tint offset=16 size=16 type=floatx4",
    );
    let filtered = run_command(format!("reflection {quoted_capture} --shader 5"));
    assert_success(&filtered, "shader shader:5 stage=fragment");

    let search = run_command(format!("shaders {quoted_capture} --find opentrypoint"));
    assert_success(&search, "match shader=shader:5 stage=fragment");
    assert_success(&search, "matches 1");
    let filtered_search = run_command(format!(
        "shaders {quoted_capture} --find opentrypoint --stage vertex"
    ));
    assert_success(&filtered_search, "matches 0");
}

#[test]
fn vulkan_shader_objects_list_dump_and_disassemble_cli() {
    let dir = TempDir::new("shader-object");
    let capture = dir.path().join("object.lcap");
    let target = SpoolTarget::beside(&capture);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let words = spirv_words();
    let mut code = Vec::with_capacity(words.len() * 4);
    for word in &words {
        code.extend_from_slice(&word.to_le_bytes());
    }
    let record = VulkanRecord::ObjectCreated {
        id: id(9),
        device: None,
        name: "object".to_owned(),
        object: Box::new(VulkanObject::ShaderObject(ShaderObject {
            flags: 0,
            stage: 0x10,
            next_stage: 0,
            link_group: 0,
            code_type: SHADER_CODE_TYPE_SPIRV,
            code,
            entry_point: "main".to_owned(),
            set_layouts: Vec::new(),
            push_constants: Vec::new(),
            specialization: Default::default(),
            required_subgroup_size: None,
            mappings: Vec::new(),
            custom_resolve: None,
        })),
    };
    objects
        .push(
            record.chunk_id(),
            record.category(),
            &record.encode().unwrap(),
        )
        .unwrap();
    for record in [VulkanRecord::FrameBegin(1), VulkanRecord::FrameEnd(1)] {
        objects
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        &capture,
        lampas_core::GraphicsApi::Vulkan,
        &[
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            Section {
                kind: SectionKind::Contents,
                spool: &ChunkSpool::new(&target),
            },
            Section {
                kind: SectionKind::Recordings,
                spool: &ChunkSpool::new(&target),
            },
            Section {
                kind: SectionKind::Frames,
                spool: &ChunkSpool::new(&target),
            },
        ],
    )
    .unwrap();
    let quoted_capture = quoted(&capture);
    let listed = run_command(format!("shaders {quoted_capture}"));
    assert_success(&listed, "9 ");
    assert_success(&listed, "fragment:main");
    let pipelines = run_command(format!("pipelines {quoted_capture}"));
    assert_success(
        &pipelines,
        &format!(
            "9 shaderObject FRAGMENT main codeType=spirv bytes={} flags=0x0 linked=0 descriptorHeap=0 sets=0 pushConstants=0 nextStage=-",
            words.len() * 4
        ),
    );
    let pipelines_json = run_command(format!("pipelines {quoted_capture} --json"));
    assert_eq!(pipelines_json.code, 0, "{}", pipelines_json.text);
    let parsed: serde_json::Value = serde_json::from_str(&pipelines_json.text).unwrap();
    assert_eq!(parsed["pipelines"][0]["id"], 9);
    assert_eq!(parsed["pipelines"][0]["kind"], "shaderObject");
    assert_eq!(parsed["pipelines"][0]["fields"]["stages"], "FRAGMENT main");
    assert!(
        parsed["pipelines"][0]["fields"]["detail"]
            .as_str()
            .unwrap()
            .starts_with("codeType=spirv")
    );
    let dump = dir.path().join("dump");
    let dumped = run_command(format!("shaders {quoted_capture} --dump {}", quoted(&dump)));
    assert_success(&dumped, "spirv ");
    assert_eq!(
        std::fs::read(dump.join("shader-9.spv")).unwrap(),
        words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>()
    );
    let asm = dir.path().join("asm");
    let disassembled = run_command(format!(
        "shaders {quoted_capture} --disassemble {}",
        quoted(&asm)
    ));
    assert_success(&disassembled, "spvasm ");
    let text = std::fs::read_to_string(asm.join("shader-9.spvasm")).unwrap();
    assert!(text.contains("OpEntryPoint"), "{text}");
    let search = run_command(format!("shaders {quoted_capture} --find opentrypoint"));
    assert_success(&search, "match shader=shaderObject:9");
    assert_success(&search, "matches 1");
}

#[test]
fn metal_reflection_constants_and_shader_search_cli() {
    let dir = TempDir::new("metal");
    let capture = dir.path().join("metal.lcap");
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct Params {
    float factor;
    float3 color;
    float values[3];
    bool enabled;
};
vertex float4 vs(uint vid [[vertex_id]],
                 constant Params &params [[buffer(0)]]) {
    return float4(params.color, 1.0);
}
"#;
    let mut data = vec![0u8; 48];
    data[0..4].copy_from_slice(&1.5f32.to_le_bytes());
    for (index, value) in [2.0f32, 3.0, 4.0].into_iter().enumerate() {
        let offset = 16 + index * 4;
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (index, value) in [5.0f32, 9.0, 13.0].into_iter().enumerate() {
        let offset = 32 + index * 4;
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    data[44] = 1;
    let records = vec![
        md_metal::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md_metal::Record::CaptureInfo(md_metal::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            executable: "probe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md_metal::Record::Resource {
            id: id(1),
            created: 1,
            resource: md_metal::ResourceDesc {
                name: "params".to_owned(),
                kind: md_metal::ResourceKind::Buffer(md_metal::BufferDesc {
                    length: 48,
                    options: 0,
                }),
            },
        },
        md_metal::Record::Library {
            id: id(2),
            library: md_metal::Library {
                source: true,
                data: source.as_bytes().to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md_metal::Record::Function {
            id: id(3),
            function: md_metal::Function {
                library: id(2),
                name: "vs".to_owned(),
            },
        },
        md_metal::Record::RenderPipeline {
            id: id(4),
            pipeline: md_metal::RenderPipelineDesc::Vertex(md_metal::VertexPipelineDesc {
                vertex_function: id(3),
                fragment_function: None,
                vertex_descriptor: None,
                color_attachments: Vec::new(),
                depth_attachment_format: None,
                stencil_attachment_format: None,
                sample_count: 1,
                alpha_to_coverage_enabled: false,
                rasterization_enabled: true,
                input_primitive_topology: 0,
                support_indirect_command_buffers: false,
                color_attachment_mapping_state: 0,
                tessellation: None,
            }),
        },
        md_metal::Record::FrameBegin(1),
        md_metal::Record::Commands {
            frame: 1,
            commands: vec![
                md_metal::Command::BeginRenderPass(md_metal::RenderPassDesc {
                    color_attachments: Vec::new(),
                    depth_attachment: None,
                    stencil_attachment: None,
                    render_target_width: 0,
                    render_target_height: 0,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                md_metal::Command::SetRenderPipelineState(Some(id(4))),
                md_metal::Command::SetVertexBuffer {
                    index: 0,
                    resource: Some(id(1)),
                    offset: 0,
                },
                md_metal::Command::DrawPrimitives(md_metal::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md_metal::Command::EndEncoding,
            ],
        },
        md_metal::Record::FrameEnd(1),
        md_metal::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data,
        },
    ];
    metal_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);

    let reflection = run_command(format!("reflection {quoted_capture}"));
    assert_success(
        &reflection,
        "binding function:3 kind=\"uniform buffer\" set=0 binding=0 array=scalar name=params size=48",
    );
    assert_success(
        &reflection,
        "layout function:3 binding=0:0 path=factor offset=0 size=4 type=float",
    );
    assert_success(
        &reflection,
        "layout function:3 binding=0:0 path=color offset=16 size=16 type=floatx3",
    );
    assert_success(&reflection, "shaders 1");
    let filtered = run_command(format!("reflection {quoted_capture} --shader 3"));
    assert_success(&filtered, "shader function:3 stage=vertex");
    let missing = run_command(format!("reflection {quoted_capture} --shader 9"));
    assert_success(&missing, "shaders 0");

    let constants = run_command(format!("constants {quoted_capture} 4"));
    assert_success(
        &constants,
        "value stage=vertex kind=constantBuffer path=factor offset=0 type=float value=1.5",
    );
    assert_success(
        &constants,
        "value stage=vertex kind=constantBuffer path=values offset=32 type=float[3] value=[5.0,9.0,13.0]",
    );
    let fragment = run_command(format!("constants {quoted_capture} 4 --stage fragment"));
    assert_success(&fragment, "event 4 frame 1 constants 0");

    let search = run_command(format!("shaders {quoted_capture} --find FACTOR"));
    assert_success(
        &search,
        "match shader=library:2 stage=vertex line=5 text=\"float factor;\"",
    );
    assert_success(&search, "matches 1");
    let filtered_search = run_command(format!(
        "shaders {quoted_capture} --find FACTOR --stage fragment"
    ));
    assert_success(&filtered_search, "matches 0");
    let limited = run_command(format!("shaders {quoted_capture} --find float --limit 1"));
    assert_success(&limited, "shown=1");
    let failure = run_command(format!("constants {quoted_capture} 1"));
    assert_eq!(failure.code, 1, "{}", failure.text);
    assert!(
        failure.text.contains("not a draw or dispatch"),
        "{}",
        failure.text
    );
}

#[test]
fn direct3d11_reflection_and_constants_cli() {
    let dir = TempDir::new("d3d11");
    let capture = dir.path().join("d3d11.lcap");
    let records = vec![
        md11::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md11::Record::CaptureInfo(md11::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xb000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md11::Record::Device(md11::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        md11::Record::Resource {
            id: id(4),
            resource: md11::ResourceDesc {
                kind: md11::ResourceKind::Buffer(md11::BufferDesc {
                    byte_width: 32,
                    usage: 0,
                    bind_flags: 16,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md11::Record::Shader {
            id: id(7),
            shader: md11::Shader {
                stage: md11::ShaderStage::Vertex,
                bytecode: dxbc_with_rdef(0xfffe),
                stream_output: None,
                class_linkage: None,
            },
        },
        md11::Record::FrameBegin(1),
        md11::Record::Commands {
            frame: 1,
            commands: vec![
                md11::Command::SetShader {
                    stage: md11::ShaderStage::Vertex,
                    shader: Some(id(7)),
                    class_instances: Vec::new(),
                },
                md11::Command::SetConstantBuffers {
                    stage: md11::ShaderStage::Vertex,
                    start_slot: 0,
                    buffers: vec![Some(id(4))],
                },
                md11::Command::DrawInstanced {
                    vertex_count_per_instance: 3,
                    instance_count: 1,
                    start_vertex: 0,
                    start_instance: 0,
                },
            ],
        },
        md11::Record::FrameEnd(1),
        md11::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(4),
            data: params_data(),
        },
    ];
    d3d11::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);

    let reflection = run_command(format!("reflection {quoted_capture}"));
    assert_success(&reflection, "shader shader:7 stage=vertex");
    assert_success(
        &reflection,
        "binding shader:7 kind=\"uniform buffer\" set=0 binding=0 array=scalar name=Params size=32",
    );
    assert_success(
        &reflection,
        "layout shader:7 binding=0:0 path=factor offset=0 size=4 type=float",
    );
    assert_success(
        &reflection,
        "layout shader:7 binding=0:0 path=tint offset=16 size=16 type=floatx4",
    );
    let filtered = run_command(format!("reflection {quoted_capture} --shader 7"));
    assert_success(&filtered, "shader shader:7 stage=vertex");

    let constants = run_command(format!("constants {quoted_capture} 3"));
    assert_success(
        &constants,
        "constant stage=vertex kind=constantBuffer name=Params offset=0 size=32 set=0 binding=0 resource=4",
    );
    assert_success(
        &constants,
        "value stage=vertex kind=constantBuffer path=factor offset=0 type=float value=2.5",
    );
    assert_success(
        &constants,
        "value stage=vertex kind=constantBuffer path=tint offset=16 type=floatx4 value=(1.0,2.0,3.0,4.0)",
    );
    let unbound = run_command(format!("constants {quoted_capture} 1"));
    assert_eq!(unbound.code, 1, "{}", unbound.text);
    assert!(
        unbound.text.contains("not a draw or dispatch"),
        "{}",
        unbound.text
    );
}

#[test]
fn direct3d12_stripped_dxil_reflection_and_constants_cli() {
    let dir = TempDir::new("d3d12-stripped-dxil");
    let capture = dir.path().join("d3d12.lcap");
    let shader = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../lampas-shader/tests/fixtures/stripped_cbuffer_cs.dxil"
    ))
    .expect("stripped DXIL fixture");
    let mut data = vec![0u8; 272];
    for (index, value) in [5.0f32, 6.0, 7.0, 8.0].into_iter().enumerate() {
        let offset = 64 + index * 4;
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    data[80..84].copy_from_slice(&2.5f32.to_le_bytes());
    for (index, value) in [9.0f32, 10.0].into_iter().enumerate() {
        let offset = 256 + index * 4;
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    data[264..268].copy_from_slice(&7u32.to_le_bytes());
    let records = vec![
        md3::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md3::Record::CaptureInfo(md3::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "godot.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md3::Record::Resource {
            id: id(1),
            created: 1,
            resource: md3::ResourceDesc {
                name: "frame".to_owned(),
                heap: md3::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md3::ResourceKind::Buffer { size: 272 },
                placement: md3::ResourcePlacement::Committed,
            },
        },
        md3::Record::RootSignature {
            id: id(20),
            root_signature: md3::RootSignature {
                node_mask: 0,
                blob: root_signature_blob(),
                library: None,
            },
        },
        md3::Record::Pipeline {
            id: id(10),
            pipeline: compute_pipeline(shader),
        },
        md3::Record::DescriptorHeap {
            id: id(30),
            heap: md3::DescriptorHeapDesc {
                heap_type: 0,
                num_descriptors: 1,
                flags: 0,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
        md3::Record::Descriptor {
            frame: 1,
            heap: id(30),
            index: 0,
            descriptor: md3::Descriptor::ConstantBufferView {
                buffer: Some(id(1)),
                offset: 0,
                size: 272,
            },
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
                commands: vec![
                    md3::Command::SetPipelineState {
                        pipeline: Some(id(10)),
                    },
                    md3::Command::SetComputeRootSignature {
                        root_signature: Some(id(20)),
                    },
                    md3::Command::SetComputeRootDescriptorTable {
                        root_parameter: 0,
                        base: md3::DescriptorRef {
                            heap: id(30),
                            index: 0,
                        },
                    },
                    md3::Command::Dispatch { x: 1, y: 1, z: 1 },
                ],
            },
        },
        md3::Record::FrameEnd(1),
        md3::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data,
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);

    let reflection = run_command(format!("reflection {quoted_capture}"));
    assert_success(&reflection, "shader pipeline:10:cs stage=compute");
    assert_success(
        &reflection,
        "binding pipeline:10:cs kind=\"uniform buffer\" set=0 binding=0 array=scalar name=Frame size=272",
    );
    assert_success(
        &reflection,
        "binding pipeline:10:cs kind=\"sampled image\" set=0 binding=0 array=scalar name=t0",
    );
    assert_success(
        &reflection,
        "binding pipeline:10:cs kind=\"storage buffer\" set=0 binding=0 array=scalar name=u0",
    );
    assert_success(
        &reflection,
        "binding pipeline:10:cs kind=sampler set=0 binding=0 array=scalar name=s0",
    );
    assert_success(
        &reflection,
        "layout pipeline:10:cs binding=0:0 path=member0 offset=0 size=64 type=floatx4x4 stride=16 rowMajor=0 inferred=1",
    );
    assert_success(
        &reflection,
        "layout pipeline:10:cs binding=0:0 path=member3 offset=96 size=48 type=float[3] stride=16 inferred=1",
    );
    assert_success(
        &reflection,
        "layout pipeline:10:cs binding=0:0 path=member6 offset=256 size=8 type=floatx2 inferred=1",
    );

    let constants = run_command(format!("constants {quoted_capture} 4"));
    assert_success(
        &constants,
        "constant stage=compute kind=constantBuffer name=Frame offset=0 size=272 set=0 binding=0 resource=1",
    );
    assert_success(
        &constants,
        "value stage=compute kind=constantBuffer path=member1 offset=64 type=floatx4 value=(5.0,6.0,7.0,8.0) inferred=1",
    );
    assert_success(
        &constants,
        "value stage=compute kind=constantBuffer path=member2 offset=80 type=float value=2.5 inferred=1",
    );
    assert_success(
        &constants,
        "value stage=compute kind=constantBuffer path=member7 offset=264 type=uint value=7 inferred=1",
    );
}

fn compute_pipeline(shader: Vec<u8>) -> md3::PipelineDesc {
    md3::PipelineDesc::Compute(Box::new(md3::ComputePipeline {
        root_signature: Some(id(20)),
        cs: shader,
        node_mask: 0,
        cached_pso: Vec::new(),
        flags: 0,
    }))
}

#[test]
fn direct3d12_constant_buffer_arrays_reflect_and_decode_slots() {
    let dir = TempDir::new("d3d12-cbuffer-array");
    for (name, fixture, range_count, expected_array) in [
        ("fixed", "cbuffer_fixed_cs68.dxil", 2u32, "2"),
        (
            "unbounded",
            "cbuffer_unbounded_cs68.dxil",
            u32::MAX,
            "4294967295",
        ),
    ] {
        let shader = std::fs::read(format!(
            "{}/../lampas-shader/tests/fixtures/{fixture}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .expect("constant buffer array DXIL fixture");
        let mut first = vec![0u8; 32];
        first[0..4].copy_from_slice(&1.5f32.to_le_bytes());
        first[16..20].copy_from_slice(&10u32.to_le_bytes());
        let mut second = vec![0u8; 32];
        second[0..4].copy_from_slice(&2.5f32.to_le_bytes());
        second[16..20].copy_from_slice(&20u32.to_le_bytes());
        let root_words: [u32; 17] = [
            2,
            1,
            24,
            0,
            0,
            0,
            0,
            0,
            36,
            1,
            44,
            2,
            range_count,
            0,
            0,
            0,
            0,
        ];
        let root_blob: Vec<u8> = root_words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let resource = |resource_id, buffer_name: &str| md3::Record::Resource {
            id: resource_id,
            created: 1,
            resource: md3::ResourceDesc {
                name: buffer_name.to_owned(),
                heap: md3::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md3::ResourceKind::Buffer { size: 32 },
                placement: md3::ResourcePlacement::Committed,
            },
        };
        let descriptor = |index, buffer| md3::Record::Descriptor {
            frame: 1,
            heap: id(30),
            index,
            descriptor: md3::Descriptor::ConstantBufferView {
                buffer: Some(buffer),
                offset: 0,
                size: 32,
            },
        };
        let capture = dir.path().join(format!("{name}.lcap"));
        let records = vec![
            md3::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
            md3::Record::CaptureInfo(md3::CaptureInfo {
                tool_version: "0.1.0".to_owned(),
                feature_level: 0xc000,
                executable: "probe.exe".to_owned(),
                started_unix_seconds: 1,
                process_id: 2,
            }),
            resource(id(1), "first"),
            resource(id(2), "second"),
            md3::Record::RootSignature {
                id: id(20),
                root_signature: md3::RootSignature {
                    node_mask: 0,
                    blob: root_blob,
                    library: None,
                },
            },
            md3::Record::Pipeline {
                id: id(10),
                pipeline: compute_pipeline(shader),
            },
            md3::Record::DescriptorHeap {
                id: id(30),
                heap: md3::DescriptorHeapDesc {
                    heap_type: 0,
                    num_descriptors: 2,
                    flags: 0,
                    node_mask: 0,
                    gpu_start: 0,
                    increment: 0,
                },
            },
            descriptor(0, id(1)),
            descriptor(1, id(2)),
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
                    commands: vec![
                        md3::Command::SetPipelineState {
                            pipeline: Some(id(10)),
                        },
                        md3::Command::SetComputeRootSignature {
                            root_signature: Some(id(20)),
                        },
                        md3::Command::SetComputeRootDescriptorTable {
                            root_parameter: 0,
                            base: md3::DescriptorRef {
                                heap: id(30),
                                index: 0,
                            },
                        },
                        md3::Command::Dispatch { x: 1, y: 1, z: 1 },
                    ],
                },
            },
            md3::Record::FrameEnd(1),
            md3::Record::Content {
                frame: 1,
                stage: ContentStage::Start,
                resource: id(1),
                data: first,
            },
            md3::Record::Content {
                frame: 1,
                stage: ContentStage::Start,
                resource: id(2),
                data: second,
            },
        ];
        direct3d_file::write(&capture, &records).unwrap();
        let quoted_capture = quoted(&capture);
        let reflection = run_command(format!("reflection {quoted_capture}"));
        assert_success(
            &reflection,
            &format!(
                "binding pipeline:10:cs kind=\"uniform buffer\" set=0 binding=0 array={expected_array} name=params size=32"
            ),
        );
        let constants = run_command(format!("constants {quoted_capture} 4"));
        assert_success(
            &constants,
            "constant stage=compute kind=constantBuffer name=params[0] offset=0 size=32 set=0 binding=0 resource=1",
        );
        assert_success(
            &constants,
            "constant stage=compute kind=constantBuffer name=params[1] offset=0 size=32 set=0 binding=1 resource=2",
        );
        assert!(
            !constants.text.contains("params[2]"),
            "unexpected extra array slot:\n{}",
            constants.text
        );
        let first_value = constants
            .text
            .find("1.5")
            .expect("first array element value");
        let second_value = constants
            .text
            .find("2.5")
            .expect("second array element value");
        assert!(
            first_value < second_value,
            "constant buffer array values were not decoded in slot order:\n{}",
            constants.text
        );
    }
}

#[test]
fn direct3d12_reflection_and_constants_cli() {
    let dir = TempDir::new("d3d12");
    let capture = dir.path().join("d3d12.lcap");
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
                name: "params".to_owned(),
                heap: md3::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md3::ResourceKind::Buffer { size: 32 },
                placement: md3::ResourcePlacement::Committed,
            },
        },
        md3::Record::RootSignature {
            id: id(20),
            root_signature: md3::RootSignature {
                node_mask: 0,
                blob: root_signature_blob(),
                library: None,
            },
        },
        md3::Record::Pipeline {
            id: id(10),
            pipeline: compute_pipeline(dxbc_with_rdef(0x4353)),
        },
        md3::Record::DescriptorHeap {
            id: id(30),
            heap: md3::DescriptorHeapDesc {
                heap_type: 0,
                num_descriptors: 1,
                flags: 0,
                node_mask: 0,
                gpu_start: 0,
                increment: 0,
            },
        },
        md3::Record::Descriptor {
            frame: 1,
            heap: id(30),
            index: 0,
            descriptor: md3::Descriptor::ConstantBufferView {
                buffer: Some(id(1)),
                offset: 0,
                size: 32,
            },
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
                commands: vec![
                    md3::Command::SetPipelineState {
                        pipeline: Some(id(10)),
                    },
                    md3::Command::SetComputeRootSignature {
                        root_signature: Some(id(20)),
                    },
                    md3::Command::SetComputeRootDescriptorTable {
                        root_parameter: 0,
                        base: md3::DescriptorRef {
                            heap: id(30),
                            index: 0,
                        },
                    },
                    md3::Command::Dispatch { x: 1, y: 1, z: 1 },
                ],
            },
        },
        md3::Record::FrameEnd(1),
        md3::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: params_data(),
        },
    ];
    direct3d_file::write(&capture, &records).unwrap();
    let quoted_capture = quoted(&capture);

    let reflection = run_command(format!("reflection {quoted_capture}"));
    assert_success(&reflection, "shader pipeline:10:cs stage=compute");
    assert_success(
        &reflection,
        "binding pipeline:10:cs kind=\"uniform buffer\" set=0 binding=0 array=scalar name=Params size=32",
    );
    assert_success(
        &reflection,
        "layout pipeline:10:cs binding=0:0 path=factor offset=0 size=4 type=float",
    );
    assert_success(
        &reflection,
        "layout pipeline:10:cs binding=0:0 path=tint offset=16 size=16 type=floatx4",
    );
    let filtered = run_command(format!("reflection {quoted_capture} --shader 10"));
    assert_success(&filtered, "shader pipeline:10:cs stage=compute");

    let constants = run_command(format!("constants {quoted_capture} 4"));
    assert_success(
        &constants,
        "constant stage=compute kind=constantBuffer name=Params offset=0 size=32 set=0 binding=0 resource=1",
    );
    assert_success(
        &constants,
        "value stage=compute kind=constantBuffer path=factor offset=0 type=float value=2.5",
    );
    assert_success(
        &constants,
        "value stage=compute kind=constantBuffer path=tint offset=16 type=floatx4 value=(1.0,2.0,3.0,4.0)",
    );
    let fragment = run_command(format!("constants {quoted_capture} 4 --stage fragment"));
    assert_success(&fragment, "event 4 frame 1 constants 0");
}
