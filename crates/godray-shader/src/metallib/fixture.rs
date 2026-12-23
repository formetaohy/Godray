use std::collections::HashMap;

pub type NodeWrite = Box<dyn FnOnce(&mut Builder) -> usize>;

pub enum FieldValue {
    Inline {
        bytes: Vec<u8>,
        align: usize,
    },
    Offset {
        write: Box<dyn FnOnce(&mut Builder) -> usize>,
    },
}

pub struct TableField {
    pub id: u16,
    pub value: FieldValue,
}

impl TableField {
    pub fn inline(id: u16, bytes: Vec<u8>, align: usize) -> Self {
        TableField {
            id,
            value: FieldValue::Inline { bytes, align },
        }
    }

    pub fn u32(id: u16, value: u32) -> Self {
        TableField::inline(id, value.to_le_bytes().to_vec(), 4)
    }

    pub fn boolean(id: u16, value: bool) -> Self {
        TableField::inline(id, vec![u8::from(value)], 1)
    }

    pub fn offset(id: u16, write: impl FnOnce(&mut Builder) -> usize + 'static) -> Self {
        TableField {
            id,
            value: FieldValue::Offset {
                write: Box::new(write),
            },
        }
    }

    pub fn text(id: u16, text: &'static str) -> Self {
        TableField::offset(id, move |builder| builder.string(text))
    }
}

pub struct Builder {
    buf: Vec<u8>,
    vtables: HashMap<Vec<u16>, usize>,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    pub fn new() -> Self {
        Builder {
            buf: Vec::new(),
            vtables: HashMap::new(),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.buf
    }

    fn pad(&mut self, align: usize) {
        while !self.buf.len().is_multiple_of(align.max(1)) {
            self.buf.push(0);
        }
    }

    fn put_u32(&mut self, value: u32) -> usize {
        let pos = self.buf.len();
        self.buf.extend_from_slice(&value.to_le_bytes());
        pos
    }

    fn patch(&mut self, pos: usize, bytes: &[u8]) {
        self.buf[pos..pos + bytes.len()].copy_from_slice(bytes);
    }

    fn patch_offset(&mut self, pos: usize, target: usize) {
        let offset = u32::try_from(target - pos).expect("forward flatbuffer offset fits u32");
        self.patch(pos, &offset.to_le_bytes());
    }

    pub fn string(&mut self, text: &str) -> usize {
        self.pad(4);
        let pos = self.put_u32(text.len() as u32);
        self.buf.extend_from_slice(text.as_bytes());
        self.buf.push(0);
        pos
    }

    pub fn scalar_vector(&mut self, elements: &[Vec<u8>], align: usize) -> usize {
        self.pad(4);
        while !(self.buf.len() + 4).is_multiple_of(align.max(1)) {
            self.put_u32(0);
        }
        let pos = self.put_u32(elements.len() as u32);
        for element in elements {
            self.buf.extend_from_slice(element);
        }
        pos
    }

    pub fn offset_vector(&mut self, writes: Vec<NodeWrite>) -> usize {
        self.pad(4);
        let pos = self.put_u32(writes.len() as u32);
        let slots: Vec<usize> = writes.iter().map(|_| self.put_u32(0)).collect();
        for (slot, write) in slots.into_iter().zip(writes) {
            let target = write(self);
            self.patch_offset(slot, target);
        }
        pos
    }

    pub fn table(&mut self, fields: Vec<TableField>) -> usize {
        let mut offsets: HashMap<u16, usize> = HashMap::new();
        let mut size = 4usize;
        let alignment = |field: &TableField| match &field.value {
            FieldValue::Inline { align, .. } => (*align).max(1),
            FieldValue::Offset { .. } => 4,
        };
        let mut ordered: Vec<&TableField> = fields.iter().collect();
        ordered.sort_by_key(|field| std::cmp::Reverse(alignment(field)));
        for field in ordered {
            while !size.is_multiple_of(alignment(field)) {
                size += 1;
            }
            offsets.insert(field.id, size);
            size += match &field.value {
                FieldValue::Inline { bytes, .. } => bytes.len(),
                FieldValue::Offset { .. } => 4,
            };
        }
        let count = fields.iter().map(|field| field.id + 1).max().unwrap_or(0) as usize;
        let mut vtable: Vec<u16> = vec![(4 + 2 * count) as u16, size as u16];
        for id in 0..count as u16 {
            vtable.push(u16::try_from(*offsets.get(&id).unwrap_or(&0)).expect("table fits vtable"));
        }
        let vpos = if let Some(existing) = self.vtables.get(&vtable) {
            *existing
        } else {
            self.pad(2);
            let pos = self.buf.len();
            for entry in &vtable {
                self.buf.extend_from_slice(&entry.to_le_bytes());
            }
            self.vtables.insert(vtable.clone(), pos);
            pos
        };
        let align = fields.iter().map(alignment).max().unwrap_or(4);
        self.pad(align);
        let pos = self.buf.len();
        self.buf.resize(pos + size, 0);
        let back = i32::try_from(pos - vpos).expect("vtable distance fits i32");
        self.patch(pos, &back.to_le_bytes());
        for field in &fields {
            if let FieldValue::Inline { bytes, .. } = &field.value {
                self.patch(pos + offsets[&field.id], bytes);
            }
        }
        let mut deferred: Vec<TableField> = fields
            .into_iter()
            .filter(|field| matches!(field.value, FieldValue::Offset { .. }))
            .collect();
        deferred.sort_by_key(|field| field.id);
        for field in deferred {
            let at = pos + offsets[&field.id];
            let FieldValue::Offset { write } = field.value else {
                unreachable!("deferred fields are offset fields");
            };
            let target = write(self);
            self.patch_offset(at, target);
        }
        pos
    }

    pub fn finish(
        &mut self,
        identifier: [u8; 4],
        root: impl FnOnce(&mut Builder) -> usize,
    ) -> Vec<u8> {
        self.put_u32(0);
        self.buf.extend_from_slice(&identifier);
        let target = root(self);
        self.patch_offset(0, target);
        self.pad(4);
        std::mem::take(&mut self.buf)
    }
}

pub fn node_id(id: u32) -> Vec<u8> {
    id.to_le_bytes().to_vec()
}

pub struct Tag {
    pub name: [u8; 4],
    pub value: Vec<u8>,
}

fn wide(name: &[u8; 4]) -> bool {
    matches!(name, b"RBUF" | b"RBUZ" | b"SBUF")
}

fn write_tag(body: &mut Vec<u8>, tag: &Tag) -> usize {
    body.extend_from_slice(&tag.name);
    if wide(&tag.name) {
        body.extend_from_slice(&(tag.value.len() as u32).to_le_bytes());
    } else {
        body.extend_from_slice(&(tag.value.len() as u16).to_le_bytes());
    }
    let value_offset = body.len();
    body.extend_from_slice(&tag.value);
    value_offset
}

fn tag_group(tags: &[Tag]) -> Vec<u8> {
    let mut body = Vec::new();
    for tag in tags {
        write_tag(&mut body, tag);
    }
    body.extend_from_slice(b"ENDT");
    let mut group = Vec::new();
    group.extend_from_slice(&(body.len() as u32 + 4).to_le_bytes());
    group.extend_from_slice(&body);
    group
}

fn tag_group_unsized(tags: &[Tag]) -> Vec<u8> {
    let mut body = Vec::new();
    for tag in tags {
        write_tag(&mut body, tag);
    }
    body.extend_from_slice(b"ENDT");
    body
}

fn empty_groups(count: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..count {
        out.extend_from_slice(&tag_group(&[]));
    }
    out
}

pub struct FixtureFunction {
    pub name: String,
    pub program: u8,
    pub reflection: Option<Vec<u8>>,
}

pub struct FixtureFunctionBitcode {
    pub name: String,
    pub program: u8,
    pub reflection: Option<Vec<u8>>,
    pub bitcode: Option<Vec<u8>>,
}

pub fn library(functions: &[FixtureFunction]) -> Vec<u8> {
    let rich: Vec<FixtureFunctionBitcode> = functions
        .iter()
        .map(|function| FixtureFunctionBitcode {
            name: function.name.clone(),
            program: function.program,
            reflection: function.reflection.clone(),
            bitcode: None,
        })
        .collect();
    library_impl(&rich)
}

pub fn library_with_bitcode(functions: &[FixtureFunctionBitcode]) -> Vec<u8> {
    library_impl(functions)
}

fn library_impl(functions: &[FixtureFunctionBitcode]) -> Vec<u8> {
    let has_reflection = functions
        .iter()
        .any(|function| function.reflection.is_some());

    let mut reflection_list = Vec::new();
    let mut reflection_offsets = Vec::new();
    if has_reflection {
        let count = functions
            .iter()
            .filter(|function| function.reflection.is_some())
            .count();
        reflection_list.extend_from_slice(&(count as u32).to_le_bytes());
        for function in functions {
            reflection_offsets.push(if function.reflection.is_some() {
                Some(reflection_list.len())
            } else {
                None
            });
        }
    }

    let mut function_list = Vec::new();
    function_list.extend_from_slice(&(functions.len() as u32).to_le_bytes());
    for (index, function) in functions.iter().enumerate() {
        let mut tags = Vec::new();
        let mut name = function.name.clone().into_bytes();
        name.push(0);
        tags.push(Tag {
            name: *b"NAME",
            value: name,
        });
        tags.push(Tag {
            name: *b"TYPE",
            value: vec![function.program],
        });
        let mut offt = Vec::new();
        for _ in 0..3 {
            offt.extend_from_slice(&0u64.to_le_bytes());
        }
        tags.push(Tag {
            name: *b"OFFT",
            value: offt,
        });
        tags.push(Tag {
            name: *b"VERS",
            value: [2u16, 5u16, 3u16, 1u16]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
        });
        let mdsz = function
            .bitcode
            .as_ref()
            .map(|bytes| bytes.len() as u64)
            .unwrap_or(0);
        tags.push(Tag {
            name: *b"MDSZ",
            value: mdsz.to_le_bytes().to_vec(),
        });
        if let Some(Some(offset)) = reflection_offsets.get(index) {
            tags.push(Tag {
                name: *b"RFLT",
                value: (*offset as u64).to_le_bytes().to_vec(),
            });
        }
        function_list.extend_from_slice(&tag_group(&tags));
    }

    let public_md = empty_groups(functions.len());
    let private_md = empty_groups(functions.len());

    let header_len = 88usize;
    let function_list_offset = header_len;
    let extension_len = if has_reflection { 4 + 2 + 16 + 4 } else { 0 };
    let extension_offset = function_list_offset + function_list.len();
    let public_offset = extension_offset + extension_len;
    let private_offset = public_offset + public_md.len();
    let module_offset = private_offset + private_md.len();
    let reflection_offset = module_offset;

    if has_reflection {
        let entries: Vec<Vec<u8>> = functions
            .iter()
            .filter_map(|function| function.reflection.clone())
            .collect();
        let mut bodies: Vec<Vec<u8>> = Vec::new();
        let mut cursor = reflection_offset + reflection_list.len();
        for airr in &entries {
            let value_file_offset = cursor + 12;
            let padding = (16 - value_file_offset % 16) % 16;
            let mut value = vec![0u8; padding];
            value.extend_from_slice(airr);
            let group = tag_group(&[Tag {
                name: *b"RBUF",
                value: value.clone(),
            }]);
            bodies.push(group.clone());
            cursor += group.len();
        }
        for group in bodies {
            reflection_list.extend_from_slice(&group);
        }
    }

    let bitcode_base = reflection_offset + reflection_list.len();
    let mut bitcode_cursor = bitcode_base;
    let mut bitcode_entries = Vec::new();
    for function in functions {
        match &function.bitcode {
            Some(bytes) => {
                bitcode_entries.push(bitcode_cursor as u64);
                bitcode_cursor += bytes.len();
            }
            None => bitcode_entries.push(0),
        }
    }
    let file_size = bitcode_cursor;

    let mut out = Vec::new();
    out.extend_from_slice(b"MTLB");
    out.extend_from_slice(&(1u16 | 0x8000).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&7u16.to_le_bytes());
    out.push(0);
    out.push(0x81);
    out.extend_from_slice(&15u16.to_le_bytes());
    out.push(0);
    out.push(0);
    out.extend_from_slice(&(file_size as u64).to_le_bytes());
    out.extend_from_slice(&(function_list_offset as u64).to_le_bytes());
    out.extend_from_slice(&(function_list.len() as u64 - 4).to_le_bytes());
    out.extend_from_slice(&(public_offset as u64).to_le_bytes());
    out.extend_from_slice(&(public_md.len() as u64).to_le_bytes());
    out.extend_from_slice(&(private_offset as u64).to_le_bytes());
    out.extend_from_slice(&(private_md.len() as u64).to_le_bytes());
    out.extend_from_slice(&(module_offset as u64).to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&function_list);
    if has_reflection {
        let mut value = Vec::new();
        value.extend_from_slice(&(reflection_offset as u64).to_le_bytes());
        value.extend_from_slice(&(reflection_list.len() as u64).to_le_bytes());
        let extension = tag_group_unsized(&[Tag {
            name: *b"RLST",
            value,
        }]);
        assert_eq!(extension.len(), extension_len);
        out.extend_from_slice(&extension);
    }
    out.extend_from_slice(&public_md);
    out.extend_from_slice(&private_md);
    out.extend_from_slice(&reflection_list);
    for function in functions {
        if let Some(bytes) = &function.bitcode {
            out.extend_from_slice(bytes);
        }
    }
    assert_eq!(out.len(), file_size);
    let mut position = header_len + 4;
    for entry in &bitcode_entries {
        if *entry == 0 {
            position += function_group_len(&out, position);
            continue;
        }
        let end = position + function_group_len(&out, position);
        let Some(relative) = out[position..end]
            .windows(4)
            .position(|window| window == b"OFFT")
        else {
            panic!("function group carries an OFFT tag");
        };
        let value_at = position + relative + 4 + 2;
        out[value_at..value_at + 8].copy_from_slice(&0u64.to_le_bytes());
        out[value_at + 8..value_at + 16].copy_from_slice(&0u64.to_le_bytes());
        out[value_at + 16..value_at + 24].copy_from_slice(&entry.to_le_bytes());
        position = end;
    }
    out
}

fn function_group_len(bytes: &[u8], position: usize) -> usize {
    let size = u32::from_le_bytes(
        bytes[position..position + 4]
            .try_into()
            .expect("group size"),
    ) as usize;
    if position + size < bytes.len() && bytes[position + size - 4..position + size] == *b"ENDT" {
        size
    } else {
        4 + size
    }
}

const TAG_KERNEL_FUNCTION: u32 = 2;
const TAG_BUFFER_ARG: u32 = 262144;
const TAG_TEXTURE_ARG: u32 = 262146;
const TAG_SAMPLER_ARG: u32 = 262145;
const TAG_STRUCT_TYPE_INFO: u32 = 524289;
const TAG_FLOAT_TYPE: u32 = 528398;
const TAG_BOOL_TYPE: u32 = 528386;
const TAG_VECTOR_TYPE: u32 = 528401;
const TAG_MATRIX_TYPE: u32 = 528403;

fn node(tag: u32, payload: Vec<TableField>) -> impl FnOnce(&mut Builder) -> usize {
    move |builder| {
        builder.table(vec![
            TableField::u32(0, tag),
            TableField::offset(1, move |nested| nested.table(payload)),
        ])
    }
}

fn node_id_vector(ids: &[u32]) -> Vec<Vec<u8>> {
    ids.iter().map(|id| id.to_le_bytes().to_vec()).collect()
}

fn struct_field(
    type_node: u32,
    offset: u32,
    size: u32,
    entries: u32,
    type_name: &'static str,
    field_name: &'static str,
) -> impl FnOnce(&mut Builder) -> usize {
    move |builder| {
        builder.table(vec![
            TableField::inline(0, type_node.to_le_bytes().to_vec(), 4),
            TableField::u32(1, offset),
            TableField::u32(2, size),
            TableField::u32(3, entries),
            TableField::text(4, type_name),
            TableField::text(5, field_name),
            TableField::inline(11, type_node.to_le_bytes().to_vec(), 4),
        ])
    }
}

pub fn kernel_reflection() -> Vec<u8> {
    let mut builder = Builder::new();
    builder.finish(*b"AIRR", |builder| {
        let nodes: Vec<NodeWrite> = vec![
            Box::new(node(TAG_FLOAT_TYPE, vec![])),
            Box::new(node(
                TAG_VECTOR_TYPE,
                vec![
                    TableField::inline(3, 0u32.to_le_bytes().to_vec(), 4),
                    TableField::u32(4, 3),
                ],
            )),
            Box::new(node(TAG_BOOL_TYPE, vec![])),
            Box::new(node(
                TAG_MATRIX_TYPE,
                vec![
                    TableField::inline(3, 0u32.to_le_bytes().to_vec(), 4),
                    TableField::u32(4, 4),
                    TableField::u32(5, 4),
                ],
            )),
            Box::new(node(
                TAG_STRUCT_TYPE_INFO,
                vec![TableField::offset(0, |builder| {
                    builder.offset_vector(vec![
                        Box::new(struct_field(0, 0, 4, 0, "float", "factor")),
                        Box::new(struct_field(1, 16, 12, 0, "float3", "color")),
                        Box::new(struct_field(0, 32, 12, 3, "float", "values")),
                        Box::new(struct_field(3, 48, 64, 0, "float4x4", "transform")),
                    ])
                })],
            )),
            Box::new(node(
                TAG_BUFFER_ARG,
                vec![
                    TableField::boolean(0, false),
                    TableField::inline(2, 0u32.to_le_bytes().to_vec(), 4),
                    TableField::inline(4, vec![1u8], 1),
                    TableField::inline(5, vec![2u8], 1),
                    TableField::inline(6, 4u32.to_le_bytes().to_vec(), 4),
                    TableField::text(10, "Params"),
                    TableField::text(11, "params"),
                ],
            )),
            Box::new(node(
                TAG_TEXTURE_ARG,
                vec![
                    TableField::boolean(0, false),
                    TableField::inline(1, 3u32.to_le_bytes().to_vec(), 4),
                    TableField::inline(3, vec![1u8], 1),
                    TableField::text(5, "texture2d<float>"),
                    TableField::text(6, "input_tex"),
                ],
            )),
            Box::new(node(
                TAG_SAMPLER_ARG,
                vec![
                    TableField::boolean(0, false),
                    TableField::inline(1, 0u32.to_le_bytes().to_vec(), 4),
                    TableField::text(3, "sampler"),
                    TableField::text(4, "smp"),
                ],
            )),
            Box::new(node(
                TAG_BUFFER_ARG,
                vec![
                    TableField::boolean(0, false),
                    TableField::inline(2, 1u32.to_le_bytes().to_vec(), 4),
                    TableField::inline(4, vec![3u8], 1),
                    TableField::inline(5, vec![1u8], 1),
                    TableField::text(10, "float"),
                    TableField::text(11, "output"),
                    TableField::inline(13, 0u32.to_le_bytes().to_vec(), 4),
                ],
            )),
            Box::new(node(
                TAG_KERNEL_FUNCTION,
                vec![
                    TableField::text(0, "process"),
                    TableField::offset(2, |builder| {
                        builder.scalar_vector(&node_id_vector(&[5, 6, 7, 8]), 4)
                    }),
                ],
            )),
        ];
        builder.table(vec![
            TableField::offset(1, move |builder| builder.offset_vector(nodes)),
            TableField::offset(4, |builder| builder.scalar_vector(&node_id_vector(&[9]), 4)),
        ])
    })
}

pub fn air_kernel_bitcode() -> Vec<u8> {
    use crate::metallib::air;
    use air::ir::*;

    let mut module = Module {
        triple: "air64_v26-apple-macosx14.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = module.ensure_type(Type::Void);
    let i32_ty = module.ensure_type(Type::Integer(32));
    let ptr1 = module.ensure_type(Type::TypedPointer {
        pointee: i32_ty,
        address_space: 1,
    });
    let vec3 = module.ensure_type(Type::Vector {
        count: 3,
        element: i32_ty,
        scalable: false,
    });
    let function_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: void_ty,
        params: vec![ptr1, vec3],
    });
    let function_ptr = module.ensure_type(Type::TypedPointer {
        pointee: function_ty,
        address_space: 0,
    });
    module.globals.push(GlobalValue {
        kind: GlobalKind::Function,
        name: "main".to_owned(),
        type_id: function_ty,
        constant: false,
        initializer: None,
        linkage: 0,
        visibility: 0,
        unnamed_addr: 0,
        thread_local: 0,
        alignment: 0,
        section: None,
        dll_storage: 0,
        comdat: None,
        attributes: 0,
        dso_local: 0,
        is_proto: false,
        calling_convention: 0,
        aliasee: 0,
        address_space: 0,
        metadata: Vec::new(),
    });
    module.value_kinds.push(ValueKind::Global(0));
    module.value_types.push(function_ptr);
    for value in [0i64, 1, 4] {
        module.constants.push(ConstantEntry {
            ty: i32_ty,
            constant: Constant::Integer { value, width: 32 },
        });
        module
            .value_kinds
            .push(ValueKind::Constant(Constant::Integer { value, width: 32 }));
        module.value_types.push(i32_ty);
    }
    let module_count = module.module_value_count();
    let ptr_arg = module_count;
    let gid_arg = module_count + 1;
    let extract = module_count + 2;
    let gep = module_count + 3;
    let loaded = module_count + 4;
    module.functions.push(FunctionBody {
        slot: 0,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![
            ValueKind::Argument,
            ValueKind::Argument,
            ValueKind::Instruction,
            ValueKind::Instruction,
            ValueKind::Instruction,
        ],
        local_types: vec![ptr1, vec3, i32_ty, ptr1, i32_ty],
        instructions: vec![
            Instruction::ExtractElement {
                vector: gid_arg,
                index: 1,
                result_ty: i32_ty,
            },
            Instruction::Gep {
                flags: 1,
                pointee_ty: i32_ty,
                result_type: ptr1,
                operands: vec![ptr_arg, extract],
            },
            Instruction::Load {
                result_ty: i32_ty,
                pointer: gep,
                alignment: 3,
                volatile: false,
                ordering: 0,
                syncscope: 0,
            },
            Instruction::Store {
                value: loaded,
                pointer: gep,
                alignment: 3,
                volatile: false,
                ordering: 0,
                syncscope: 0,
            },
            Instruction::Ret { operand: None },
        ],
        instruction_values: vec![Some(extract), Some(gep), Some(loaded), None, None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    });
    let make_int = |module: &mut Module, value: i64| -> MdRef {
        let id = module
            .constants
            .iter()
            .position(|entry| {
                matches!(entry.constant, Constant::Integer { value: entry_value, .. } if entry_value == value)
            })
            .map(|index| (module.globals.len() + index) as u32)
            .expect("fixture constant exists");
        module.i32_metadata(id)
    };
    let string = |module: &mut Module, text: &str| module.metadata_string(text);
    let arg0 = vec![
        make_int(&mut module, 0),
        string(&mut module, "air.buffer"),
        string(&mut module, "air.location_index"),
        make_int(&mut module, 0),
        make_int(&mut module, 1),
        string(&mut module, "air.read_write"),
        string(&mut module, "air.address_space"),
        make_int(&mut module, 1),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "out"),
    ];
    let node0 = module.metadata.node(arg0);
    let arg1 = vec![
        make_int(&mut module, 1),
        string(&mut module, "air.thread_position_in_grid"),
        string(&mut module, "air.arg_type_name"),
        string(&mut module, "uint3"),
        string(&mut module, "air.arg_name"),
        string(&mut module, "gid"),
    ];
    let node1 = module.metadata.node(arg1);
    let inputs = module
        .metadata
        .node(vec![MdRef::Item(node0), MdRef::Item(node1)]);
    let outputs = module.metadata.node(Vec::new());
    let fn_value = module.metadata.value(function_ptr, 0);
    let entry = module.metadata.node(vec![
        MdRef::Item(fn_value),
        MdRef::Item(outputs),
        MdRef::Item(inputs),
    ]);
    module
        .metadata
        .named
        .push(("air.kernel".to_owned(), vec![MdRef::Item(entry)]));
    air::encode(&module).expect("fixture kernel encodes")
}
