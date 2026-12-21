use lampas_shader::dxil::metadata;
use lampas_shader::dxil::module;
use lampas_shader::dxil::reflect;
use lampas_shader::interface::ScalarKind;
use lampas_shader::layout::LayoutType;

struct BitWriter {
    words: Vec<u32>,
    scratch: u64,
    bits: u32,
    width: u32,
    saved_width: Vec<u32>,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            words: Vec::new(),
            scratch: 0,
            bits: 0,
            width: 2,
            saved_width: Vec::new(),
        }
    }

    fn write(&mut self, value: u64, count: u32) {
        if count == 0 {
            return;
        }
        let mut value = value & ((1u64 << count) - 1);
        let mut count = count;
        while count > 0 {
            let take = (32 - self.bits).min(count);
            self.scratch |= (value & ((1u64 << take) - 1)) << self.bits;
            self.bits += take;
            value >>= take;
            count -= take;
            if self.bits == 32 {
                self.words.push((self.scratch & 0xffff_ffff) as u32);
                self.scratch = 0;
                self.bits = 0;
            }
        }
    }

    fn vbr(&mut self, value: u64, width: u32) {
        let mut value = value;
        let payload = width - 1;
        loop {
            let chunk = value & ((1u64 << payload) - 1);
            value >>= payload;
            if value == 0 {
                self.write(chunk, width);
                break;
            }
            self.write(chunk | (1 << payload), width);
        }
    }

    fn align32(&mut self) {
        if self.bits != 0 {
            self.write(0, 32 - self.bits);
        }
    }

    fn unabbrev_record(&mut self, code: u64, fields: &[u64]) {
        self.write(3, self.width);
        self.vbr(code, 6);
        self.vbr(fields.len() as u64, 6);
        for field in fields {
            self.vbr(*field, 6);
        }
    }

    fn begin_block(&mut self, id: u32, width: u32) -> usize {
        self.write(1, self.width);
        self.vbr(u64::from(id), 8);
        self.vbr(u64::from(width), 4);
        self.align32();
        let patch = self.words.len();
        self.words.push(0);
        self.saved_width.push(self.width);
        self.width = width;
        patch
    }

    fn end_block(&mut self, patch: usize) {
        self.write(0, self.width);
        self.align32();
        let end = self.words.len();
        self.words[patch] = (end - patch - 1) as u32;
        self.width = self.saved_width.pop().expect("balanced");
    }

    fn bytes(mut self) -> Vec<u8> {
        self.align32();
        let mut out = Vec::new();
        for word in &self.words {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out
    }
}

const TYPE_INTEGER: u64 = 7;
const TYPE_FLOAT: u64 = 3;
const TYPE_ARRAY: u64 = 11;
const TYPE_VECTOR: u64 = 12;
const TYPE_STRUCT_NAME: u64 = 19;
const TYPE_STRUCT_NAMED: u64 = 20;
const TYPE_POINTER: u64 = 8;
const TYPE_NUMENTRY: u64 = 1;
const CST_SETTYPE: u64 = 1;
const CST_UNDEF: u64 = 3;
const CST_INTEGER: u64 = 4;
const MD_STRING: u64 = 1;
const MD_VALUE: u64 = 2;
const MD_NODE: u64 = 3;
const MD_NAME: u64 = 4;
const MD_NAMED_NODE: u64 = 10;
const MODULE_GLOBALVAR: u64 = 7;
const MODULE_FUNCTION: u64 = 8;

fn zigzag(value: i64) -> u64 {
    if value < 0 {
        ((-value) as u64) << 1 | 1
    } else {
        (value as u64) << 1
    }
}

fn build_module() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write(u32::from_le_bytes(*b"BC\xc0\xde") as u64, 32);
    let module_patch = w.begin_block(8, 3);

    let type_patch = w.begin_block(17, 3);
    w.unabbrev_record(TYPE_NUMENTRY, &[14]);
    w.unabbrev_record(2, &[]);
    w.unabbrev_record(TYPE_INTEGER, &[32]);
    w.unabbrev_record(TYPE_FLOAT, &[]);
    w.unabbrev_record(TYPE_VECTOR, &[3, 1]);
    w.unabbrev_record(TYPE_VECTOR, &[4, 2]);
    w.unabbrev_record(TYPE_VECTOR, &[3, 2]);
    w.unabbrev_record(TYPE_VECTOR, &[2, 2]);
    w.unabbrev_record(TYPE_ARRAY, &[3, 6]);
    let params_name: Vec<u64> = "struct.Params".bytes().map(u64::from).collect();
    w.unabbrev_record(TYPE_STRUCT_NAME, &params_name);
    w.unabbrev_record(TYPE_STRUCT_NAMED, &[0, 4, 5, 7]);
    w.unabbrev_record(TYPE_ARRAY, &[4, 2]);
    let host_name: Vec<u64> = "hostlayout.Globals".bytes().map(u64::from).collect();
    w.unabbrev_record(TYPE_STRUCT_NAME, &host_name);
    w.unabbrev_record(TYPE_STRUCT_NAMED, &[0, 8, 9, 3]);
    w.unabbrev_record(TYPE_POINTER, &[1, 0]);
    w.unabbrev_record(TYPE_POINTER, &[10, 0]);
    w.unabbrev_record(21, &[0, 0]);
    w.end_block(type_patch);

    w.unabbrev_record(MODULE_GLOBALVAR, &[12, 0, 0, 0, 0, 0, 0]);
    w.unabbrev_record(MODULE_FUNCTION, &[13, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

    let const_patch = w.begin_block(11, 3);
    w.unabbrev_record(CST_SETTYPE, &[1]);
    w.unabbrev_record(CST_INTEGER, &[zigzag(1)]);
    w.unabbrev_record(CST_INTEGER, &[zigzag(9)]);
    w.unabbrev_record(CST_INTEGER, &[zigzag(0)]);
    w.unabbrev_record(CST_INTEGER, &[zigzag(2)]);
    w.unabbrev_record(CST_INTEGER, &[zigzag(1)]);
    w.unabbrev_record(CST_INTEGER, &[zigzag(144)]);
    w.end_block(const_patch);

    let const_patch = w.begin_block(11, 3);
    w.unabbrev_record(CST_SETTYPE, &[1]);
    w.unabbrev_record(CST_INTEGER, &[zigzag(0)]);
    w.unabbrev_record(CST_SETTYPE, &[12]);
    w.unabbrev_record(CST_UNDEF, &[]);
    w.end_block(const_patch);

    let md_patch = w.begin_block(15, 3);

    let mut next = 1u64;
    macro_rules! string {
        ($value:expr) => {{
            let bytes: Vec<u64> = $value.bytes().map(u64::from).collect();
            w.unabbrev_record(MD_STRING, &bytes);
            let id = next;
            next += 1;
            id
        }};
    }
    macro_rules! node {
        ($fields:expr) => {{
            w.unabbrev_record(MD_NODE, $fields);
            let id = next;
            next += 1;
            id
        }};
    }
    macro_rules! value {
        ($ty:expr, $val:expr) => {{
            w.unabbrev_record(MD_VALUE, &[$ty, $val]);
            let id = next;
            next += 1;
            id
        }};
    }

    let ident = string!("test compiler");
    let v_major = value!(1, 2);
    let v_minor = value!(1, 3);
    let version_node = node!(&[v_major, v_minor]);
    let val_major = value!(1, 2);
    let val_minor = value!(1, 3);
    let valver_node = node!(&[val_major, val_minor]);
    let cs = string!("cs");
    let sm_major = value!(1, 5);
    let sm_minor = value!(1, 4);
    let model_node = node!(&[cs, sm_major, sm_minor]);
    let empty = string!("");
    let undef_hostlayout = value!(12, 9);
    let zero_id = value!(1, 4);
    let space2 = value!(1, 5);
    let reg1 = value!(1, 6);
    let range1 = value!(1, 2);
    let size144 = value!(1, 7);
    let cbuffer_record = node!(&[
        zero_id,
        undef_hostlayout,
        empty,
        space2,
        reg1,
        range1,
        size144,
        0
    ]);
    let cbuffer_list = node!(&[cbuffer_record]);
    let resources = node!(&[0, 0, cbuffer_list, 0]);
    let main_fn = value!(13, 1);
    let main_name = string!("main");
    let one = value!(1, 2);
    let threads = node!(&[one, one, one]);
    let props = node!(&[4, threads]);
    let entry = node!(&[main_fn, main_name, 0, 0, props]);
    let entries = node!(&[entry]);
    let _ = next;

    for (name, target) in [
        ("llvm.ident", ident - 1),
        ("dx.version", version_node - 1),
        ("dx.valver", valver_node - 1),
        ("dx.shaderModel", model_node - 1),
        ("dx.resources", resources - 1),
        ("dx.entryPoints", entries - 1),
    ] {
        let bytes: Vec<u64> = name.bytes().map(u64::from).collect();
        w.unabbrev_record(MD_NAME, &bytes);
        w.unabbrev_record(MD_NAMED_NODE, &[target]);
    }

    w.end_block(md_patch);
    w.end_block(module_patch);
    w.bytes()
}

fn dxil_chunk(bitcode: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(0x0005_0000u32).to_le_bytes());
    out.extend_from_slice(&((bitcode.len() / 4 + 2) as u32).to_le_bytes());
    out.extend_from_slice(b"DXIL");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&(bitcode.len() as u32).to_le_bytes());
    out.extend_from_slice(bitcode);
    out
}

fn container(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"DXBC");
    out.extend_from_slice(&[0u8; 16]);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
    let table = out.len();
    out.resize(out.len() + chunks.len() * 4, 0);
    for (index, (fourcc, data)) in chunks.iter().enumerate() {
        let offset = out.len() as u32;
        out[table + index * 4..table + index * 4 + 4].copy_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&fourcc[..]);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
    let total = out.len() as u32;
    out[24..28].copy_from_slice(&total.to_le_bytes());
    out
}

#[test]
fn parses_synthetic_module() {
    let bitcode = build_module();
    let module = module::parse(&bitcode).expect("parse");
    assert!(matches!(
        module.types[1],
        lampas_shader::dxil::module::IrType::Integer(32)
    ));
    let metadata = metadata::decode(&module).expect("decode");
    assert_eq!(metadata.shader_model, "cs");
    assert_eq!(metadata.cbuffers.len(), 1);
    let cbuffer = &metadata.cbuffers[0];
    assert_eq!(cbuffer.space, 2);
    assert_eq!(cbuffer.register, 1);
    assert_eq!(cbuffer.size, 144);
}

#[test]
fn cbuffer_layout_matches_hlsl_packing() {
    let bitcode = build_module();
    let module = module::parse(&bitcode).expect("parse");
    let metadata = metadata::decode(&module).expect("decode");
    let cbuffer = &metadata.cbuffers[0];
    let layout = metadata::cbuffer_layout(&module, &metadata.structs, cbuffer).expect("layout");
    let LayoutType::Struct { members, size, .. } = &layout else {
        panic!("expected struct layout");
    };
    assert_eq!(*size, 144);
    assert_eq!(members.len(), 3);
    assert_eq!(members[0].offset, 0);
    assert_eq!(members[1].offset, 80);
    assert_eq!(members[2].offset, 132);
    let LayoutType::Struct {
        members: params, ..
    } = &members[0].ty
    else {
        panic!("expected nested struct");
    };
    assert_eq!(params[0].offset, 0);
    assert_eq!(params[1].offset, 16);
    assert_eq!(params[2].offset, 32);
    assert!(matches!(
        members[2].ty,
        LayoutType::Vector {
            scalar: lampas_shader::interface::ScalarType {
                kind: ScalarKind::UnsignedInt,
                width: 32
            },
            count: 3
        }
    ));
    let LayoutType::Array { stride, length, .. } = &members[1].ty else {
        panic!("expected array");
    };
    assert_eq!(*stride, 16);
    assert_eq!(*length, Some(4));
}

#[test]
fn reflection_from_container() {
    let bitcode = build_module();
    let code = container(&[(b"DXIL", dxil_chunk(&bitcode))]);
    let reflection = reflect::reflection(&code).expect("ok").expect("some");
    assert_eq!(reflection.constant_buffers.len(), 1);
    let cbuffer = &reflection.constant_buffers[0];
    assert_eq!(cbuffer.space, 2);
    assert_eq!(cbuffer.register, 1);
    assert!(
        reflection
            .bindings
            .iter()
            .any(|binding| binding.register == 1 && binding.space == 2)
    );
}

#[test]
fn malformed_bitcode_fails_fast() {
    let result = module::parse(&[0u8; 16]);
    assert!(result.is_err());
}

#[test]
fn node_entry_attributes() {
    let bitcode = build_module();
    let module = module::parse(&bitcode).expect("parse");
    let metadata = metadata::decode(&module).expect("decode");
    assert!(metadata.nodes.is_empty());
}

#[test]
fn metadata_component_types_map_native_low_precision_scalars() {
    use lampas_shader::ScalarType;
    let scalar = |kind, width| Some(ScalarType { kind, width });
    assert_eq!(
        metadata::scalar_for(metadata::COMP_TYPE_I8),
        scalar(ScalarKind::SignedInt, 8)
    );
    assert_eq!(
        metadata::scalar_for(metadata::COMP_TYPE_U8),
        scalar(ScalarKind::UnsignedInt, 8)
    );
    assert_eq!(
        metadata::scalar_for(metadata::COMP_TYPE_F8_E4M3),
        scalar(ScalarKind::Float8E4M3, 8)
    );
    assert_eq!(
        metadata::scalar_for(metadata::COMP_TYPE_F8_E5M2),
        scalar(ScalarKind::Float8E5M2, 8)
    );
    assert_eq!(
        metadata::scalar_for(metadata::COMP_TYPE_BFLOAT16),
        scalar(ScalarKind::BFloat16, 16)
    );
}
