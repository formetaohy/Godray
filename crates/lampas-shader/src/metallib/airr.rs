use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::error::{Error, Result};

use super::airr_schema::SCHEMA;
use super::flatbuffer::{Buf, FlatResult, Table, malformed};
use super::schema::{Base, Enum, Field, Object, Type};

const MAX_DEPTH: u32 = 64;

#[derive(Clone, Debug)]
pub enum Value {
    Bool(bool),
    Integer(i64),
    Unsigned(u64),
    Real(f64),
    Enum {
        name: Option<&'static str>,
        value: i64,
    },
    Text(String),
    Object(Rc<Obj>),
    List(Rc<Vec<Value>>),
    Missing,
    Unknown {
        tag: u32,
    },
}

#[derive(Debug)]
pub struct Obj {
    pub kind: &'static str,
    pub fields: Vec<(&'static str, Value)>,
}

impl Obj {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields
            .iter()
            .find(|(field, _)| *field == name)
            .map(|(_, value)| value)
    }

    pub fn integer(&self, name: &str) -> Option<u64> {
        match self.get(name) {
            Some(Value::Unsigned(value)) => Some(*value),
            Some(Value::Integer(value)) => u64::try_from(*value).ok(),
            _ => None,
        }
    }

    pub fn boolean(&self, name: &str) -> Option<bool> {
        match self.get(name) {
            Some(Value::Bool(value)) => Some(*value),
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.get(name) {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        }
    }

    pub fn object(&self, name: &str) -> Option<&Rc<Obj>> {
        match self.get(name) {
            Some(Value::Object(object)) => Some(object),
            _ => None,
        }
    }

    pub fn list(&self, name: &str) -> Option<&Rc<Vec<Value>>> {
        match self.get(name) {
            Some(Value::List(list)) => Some(list),
            _ => None,
        }
    }
}

pub struct Reflection {
    pub root: Rc<Obj>,
    pub nodes: Vec<Rc<Obj>>,
}

impl Reflection {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let buf = Buf { bytes };
        let root_table = buf.root(SCHEMA.identifier)?;
        let decoder = Decoder::new(&buf);
        let root = decoder.table(&root_table, SCHEMA.root, 0)?;
        let nodes = match root.get("nodes") {
            Some(Value::List(list)) => list
                .iter()
                .filter_map(|value| match value {
                    Value::Object(object) if object.kind == "Node" => {
                        object.object("node").cloned()
                    }
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        Ok(Reflection { root, nodes })
    }

    pub fn node(&self, value: &Value) -> Option<Rc<Obj>> {
        let Value::Object(object) = value else {
            return None;
        };
        if object.kind != "NodeId" {
            return Some(object.clone());
        }
        let id = object.integer("id")?;
        self.nodes.get(usize::try_from(id).ok()?).cloned()
    }

    pub fn functions(&self, list: &str) -> Vec<Rc<Obj>> {
        let Some(ids) = self.root.list(list) else {
            return Vec::new();
        };
        ids.iter().filter_map(|value| self.node(value)).collect()
    }
}

struct Decoder<'a> {
    buf: &'a Buf<'a>,
    cache: RefCell<HashMap<(usize, i32), Rc<Obj>>>,
    budget: Cell<i64>,
}

impl<'a> Decoder<'a> {
    fn new(buf: &'a Buf<'a>) -> Self {
        Decoder {
            buf,
            cache: RefCell::new(HashMap::new()),
            budget: Cell::new(16 * buf.bytes.len() as i64 + 4096),
        }
    }

    fn charge(&self, amount: usize) -> FlatResult<()> {
        let remaining = self.budget.get() - amount as i64;
        if remaining < 0 {
            return Err(malformed(
                "reflection data decodes beyond its buffer budget",
            ));
        }
        self.budget.set(remaining);
        Ok(())
    }

    fn object(index: i32) -> FlatResult<&'static Object> {
        let slot =
            usize::try_from(index).map_err(|_| malformed("schema object index is negative"))?;
        SCHEMA
            .objects
            .get(slot)
            .ok_or_else(|| malformed("schema object index is out of range"))
    }

    fn enumeration(index: i32) -> FlatResult<&'static Enum> {
        let slot =
            usize::try_from(index).map_err(|_| malformed("schema enum index is negative"))?;
        SCHEMA
            .enums
            .get(slot)
            .ok_or_else(|| malformed("schema enum index is out of range"))
    }

    fn scalar_size(ty: Type) -> Option<u32> {
        match ty.base {
            Base::Obj => Self::object(ty.index)
                .ok()
                .filter(|object| object.is_struct)
                .map(|object| object.bytesize.max(0) as u32),
            other => other.scalar_size(),
        }
    }

    fn scalar(&self, ty: Type, pos: usize) -> FlatResult<Value> {
        let value = match ty.base {
            Base::Utype | Base::Ubyte => Value::Unsigned(u64::from(self.buf.u8(pos)?)),
            Base::Utype32 | Base::Uint => Value::Unsigned(u64::from(self.buf.u32(pos)?)),
            Base::Bool => Value::Bool(self.buf.u8(pos)? != 0),
            Base::Byte => Value::Integer(i64::from(self.buf.i8(pos)?)),
            Base::Short => Value::Integer(i64::from(self.buf.i16(pos)?)),
            Base::Ushort => Value::Unsigned(u64::from(self.buf.u16(pos)?)),
            Base::Int => Value::Integer(i64::from(self.buf.i32(pos)?)),
            Base::Long => Value::Integer(self.buf.i64(pos)?),
            Base::Ulong => Value::Unsigned(self.buf.u64(pos)?),
            Base::Float => Value::Real(f64::from(self.buf.f32(pos)?)),
            Base::Double => Value::Real(self.buf.f64(pos)?),
            _ => return Err(malformed("unsupported scalar type in reflection data")),
        };
        Ok(self.enumerate(ty, value))
    }

    fn enumerate(&self, ty: Type, value: Value) -> Value {
        if ty.index < 0 {
            return value;
        }
        let numeric = match value {
            Value::Unsigned(unsigned) => unsigned as i64,
            Value::Integer(integer) => integer,
            _ => return value,
        };
        let name = Self::enumeration(ty.index).ok().and_then(|enumeration| {
            enumeration
                .values
                .iter()
                .find(|(_, number)| *number == numeric)
                .map(|(name, _)| *name)
        });
        Value::Enum {
            name,
            value: numeric,
        }
    }

    fn default(&self, field: &Field) -> Value {
        let value = match field.ty.base {
            Base::Utype | Base::Utype32 | Base::Ubyte | Base::Ushort | Base::Uint | Base::Ulong => {
                Value::Unsigned(field.default_integer as u64)
            }
            Base::Bool => Value::Bool(field.default_integer != 0),
            Base::Float | Base::Double => Value::Real(field.default_real),
            _ => Value::Integer(field.default_integer),
        };
        self.enumerate(field.ty, value)
    }

    fn structure(&self, index: i32, pos: usize, depth: u32) -> FlatResult<Rc<Obj>> {
        if depth > MAX_DEPTH {
            return Err(malformed("reflection data nests beyond its depth limit"));
        }
        let object = Self::object(index)?;
        let mut fields = Vec::with_capacity(object.fields.len());
        for field in object.fields {
            let field_pos = pos
                .checked_add(field.offset as usize)
                .ok_or_else(|| malformed("struct field offset overflow"))?;
            let value = match field.ty.base {
                Base::Obj => {
                    self.charge(1)?;
                    Value::Object(self.structure(field.ty.index, field_pos, depth + 1)?)
                }
                Base::Array => {
                    self.charge(1)?;
                    self.array(field.ty, field_pos, depth + 1)?
                }
                scalar if scalar.scalar_size().is_some() => self.scalar(field.ty, field_pos)?,
                _ => {
                    return Err(malformed(
                        "unsupported struct field type in reflection data",
                    ));
                }
            };
            fields.push((field.name, value));
        }
        Ok(Rc::new(Obj {
            kind: object.name,
            fields,
        }))
    }

    fn array(&self, ty: Type, pos: usize, depth: u32) -> FlatResult<Value> {
        let stride = match ty.element.scalar_size() {
            Some(size) => size as usize,
            None => {
                if ty.element == Base::Obj {
                    Self::object(ty.index)?.bytesize.max(0) as usize
                } else {
                    return Err(malformed(
                        "unsupported array element type in reflection data",
                    ));
                }
            }
        };
        let count = ty.fixed_length as usize;
        let mut elements = Vec::with_capacity(count);
        for index in 0..count {
            let element_pos = pos + index * stride;
            let value = if ty.element == Base::Obj {
                Value::Object(self.structure(ty.index, element_pos, depth)?)
            } else {
                let scalar_type = Type {
                    base: ty.element,
                    element: Base::None,
                    index: -1,
                    fixed_length: 0,
                };
                self.scalar(scalar_type, element_pos)?
            };
            elements.push(value);
        }
        Ok(Value::List(Rc::new(elements)))
    }

    fn table(&self, table: &Table<'a>, index: i32, depth: u32) -> FlatResult<Rc<Obj>> {
        if depth > MAX_DEPTH {
            return Err(malformed("reflection data nests beyond its depth limit"));
        }
        if let Some(cached) = self.cache.borrow().get(&(table.pos(), index)) {
            return Ok(cached.clone());
        }
        let decoded = self.table_uncached(table, index, depth)?;
        self.cache
            .borrow_mut()
            .insert((table.pos(), index), decoded.clone());
        Ok(decoded)
    }

    fn table_uncached(&self, table: &Table<'a>, index: i32, depth: u32) -> FlatResult<Rc<Obj>> {
        let object = Self::object(index)?;
        self.charge(object.fields.len())?;
        let mut fields = Vec::with_capacity(object.fields.len());
        for field in object.fields {
            if field.deprecated {
                continue;
            }
            let size = Self::scalar_size(field.ty).unwrap_or(4) as usize;
            let position = table.field(field.id, size)?;
            let value = if field.ty.base.scalar_size().is_some() {
                match position {
                    Some(pos) => self.scalar(field.ty, pos)?,
                    None => self.default(field),
                }
            } else {
                let Some(pos) = position else {
                    fields.push((field.name, Value::Missing));
                    continue;
                };
                match field.ty.base {
                    Base::String => {
                        let target = self.buf.deref(pos)?;
                        let text = self.buf.string(target)?;
                        self.charge(text.len())?;
                        Value::Text(text)
                    }
                    Base::Obj => {
                        let nested = Self::object(field.ty.index)?;
                        if nested.is_struct {
                            Value::Object(self.structure(field.ty.index, pos, depth + 1)?)
                        } else {
                            let target = self.buf.deref(pos)?;
                            let nested_table = self.buf.table(target)?;
                            Value::Object(self.table(&nested_table, field.ty.index, depth + 1)?)
                        }
                    }
                    Base::Union => {
                        let enumeration = Self::enumeration(field.ty.index)?;
                        let tag_field = object
                            .fields
                            .iter()
                            .find(|candidate| candidate.id + 1 == field.id)
                            .ok_or_else(|| {
                                malformed("union type field is missing in reflection data")
                            })?;
                        let tag_size = tag_field
                            .ty
                            .base
                            .scalar_size()
                            .ok_or_else(|| malformed("union type field is not scalar"))?
                            as usize;
                        let tag = match table.field(tag_field.id, tag_size)? {
                            Some(tag_pos) => match self.scalar(tag_field.ty, tag_pos)? {
                                Value::Unsigned(value) => value as u32,
                                Value::Integer(value) => value.max(0) as u32,
                                Value::Enum { value, .. } => value.max(0) as u32,
                                _ => 0,
                            },
                            None => tag_field.default_integer.max(0) as u32,
                        };
                        let target = self.buf.deref(pos)?;
                        self.union(enumeration, tag, target, depth + 1)?
                    }
                    Base::Vector => {
                        let target = self.buf.deref(pos)?;
                        self.vector(field.ty, target, depth + 1)?
                    }
                    _ => return Err(malformed("unsupported field type in reflection data")),
                }
            };
            fields.push((field.name, value));
        }
        Ok(Rc::new(Obj {
            kind: object.name,
            fields,
        }))
    }

    fn union(
        &self,
        enumeration: &'static Enum,
        tag: u32,
        pos: usize,
        depth: u32,
    ) -> FlatResult<Value> {
        let slot = enumeration
            .values
            .iter()
            .position(|(_, value)| *value == i64::from(tag));
        let member = slot
            .and_then(|slot| enumeration.union_objects.get(slot))
            .copied();
        match member {
            Some(index) if index >= 0 => {
                let table = self.buf.table(pos)?;
                Ok(Value::Object(self.table(&table, index, depth)?))
            }
            _ => Ok(Value::Unknown { tag }),
        }
    }

    fn vector(&self, ty: Type, pos: usize, depth: u32) -> FlatResult<Value> {
        let stride = match ty.element {
            Base::String => 4,
            Base::Obj => {
                let object = Self::object(ty.index)?;
                if object.is_struct {
                    object.bytesize.max(0) as usize
                } else {
                    4
                }
            }
            scalar => scalar
                .scalar_size()
                .ok_or_else(|| malformed("unsupported vector element type in reflection data"))?
                as usize,
        };
        let (len, start) = self.buf.vector(pos, stride)?;
        self.charge(len)?;
        let mut elements = Vec::with_capacity(len);
        for index in 0..len {
            let element_pos = start + index * stride;
            let value = match ty.element {
                Base::String => {
                    let target = self.buf.deref(element_pos)?;
                    Value::Text(self.buf.string(target)?)
                }
                Base::Obj => {
                    let object = Self::object(ty.index)?;
                    if object.is_struct {
                        Value::Object(self.structure(ty.index, element_pos, depth)?)
                    } else {
                        let target = self.buf.deref(element_pos)?;
                        let table = self.buf.table(target)?;
                        Value::Object(self.table(&table, ty.index, depth)?)
                    }
                }
                scalar => {
                    let scalar_type = Type {
                        base: scalar,
                        element: Base::None,
                        index: -1,
                        fixed_length: 0,
                    };
                    self.scalar(scalar_type, element_pos)?
                }
            };
            elements.push(value);
        }
        Ok(Value::List(Rc::new(elements)))
    }
}

pub fn parse(bytes: &[u8]) -> Result<Reflection> {
    Reflection::parse(bytes)
}

pub fn unsupported(detail: String) -> Error {
    Error::MetallibUnsupported(detail)
}
