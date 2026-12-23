use godray_core::CallStack;
use godray_core::binary::{Reader, Writer};

use crate::codec::{get_vec, put_vec};
use crate::error::Result;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct D3dFaultReport {
    pub frame: Option<u32>,
    pub event: Option<u32>,
    pub operation: String,
    pub reason: i32,
    pub device_state: u32,
    pub breadcrumbs: Vec<D3dAutoBreadcrumb>,
    pub page_fault: Option<D3dPageFault>,
    pub debug_messages: Vec<D3dDebugMessage>,
    pub call_stack: CallStack,
}

impl D3dFaultReport {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self.frame {
            Some(frame) => {
                writer.bool(true);
                writer.u32(frame);
            }
            None => writer.bool(false),
        }
        match self.event {
            Some(event) => {
                writer.bool(true);
                writer.u32(event);
            }
            None => writer.bool(false),
        }
        writer.string(&self.operation)?;
        writer.i32(self.reason);
        writer.u32(self.device_state);
        put_vec(writer, &self.breadcrumbs, |writer, breadcrumb| {
            breadcrumb.encode(writer)
        })?;
        match &self.page_fault {
            Some(page_fault) => {
                writer.bool(true);
                page_fault.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_vec(writer, &self.debug_messages, |writer, message| {
            message.encode(writer)
        })?;
        self.call_stack.encode(writer)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let frame = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        let event = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        let operation = reader.string()?;
        let reason = reader.i32()?;
        let device_state = reader.u32()?;
        let breadcrumbs = get_vec(reader, D3dAutoBreadcrumb::decode)?;
        let page_fault = if reader.bool()? {
            Some(D3dPageFault::decode(reader)?)
        } else {
            None
        };
        let debug_messages = get_vec(reader, D3dDebugMessage::decode)?;
        let call_stack = CallStack::decode(reader)?;
        Ok(Self {
            frame,
            event,
            operation,
            reason,
            device_state,
            breadcrumbs,
            page_fault,
            debug_messages,
            call_stack,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct D3dDebugMessage {
    pub frame: Option<u32>,
    pub event: Option<u32>,
    pub severity: u32,
    pub category: u32,
    pub id: u32,
    pub description: String,
}

impl D3dDebugMessage {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self.frame {
            Some(frame) => {
                writer.bool(true);
                writer.u32(frame);
            }
            None => writer.bool(false),
        }
        match self.event {
            Some(event) => {
                writer.bool(true);
                writer.u32(event);
            }
            None => writer.bool(false),
        }
        writer.u32(self.severity);
        writer.u32(self.category);
        writer.u32(self.id);
        writer.string(&self.description)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            frame: if reader.bool()? {
                Some(reader.u32()?)
            } else {
                None
            },
            event: if reader.bool()? {
                Some(reader.u32()?)
            } else {
                None
            },
            severity: reader.u32()?,
            category: reader.u32()?,
            id: reader.u32()?,
            description: reader.string()?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct D3dAutoBreadcrumb {
    pub command_list: String,
    pub command_queue: String,
    pub breadcrumb_count: u32,
    pub last_breadcrumb: Option<u32>,
    pub operations: Vec<u32>,
}

impl D3dAutoBreadcrumb {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.command_list)?;
        writer.string(&self.command_queue)?;
        writer.u32(self.breadcrumb_count);
        match self.last_breadcrumb {
            Some(value) => {
                writer.bool(true);
                writer.u32(value);
            }
            None => writer.bool(false),
        }
        put_vec(writer, &self.operations, |writer, operation| {
            writer.u32(*operation);
            Ok(())
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            command_list: reader.string()?,
            command_queue: reader.string()?,
            breadcrumb_count: reader.u32()?,
            last_breadcrumb: if reader.bool()? {
                Some(reader.u32()?)
            } else {
                None
            },
            operations: get_vec(reader, |reader| Ok(reader.u32()?))?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct D3dPageFault {
    pub address: u64,
    pub flags: u32,
    pub existing_allocations: Vec<D3dDredAllocation>,
    pub recent_freed_allocations: Vec<D3dDredAllocation>,
}

impl D3dPageFault {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.address);
        writer.u32(self.flags);
        put_vec(writer, &self.existing_allocations, |writer, allocation| {
            allocation.encode(writer)
        })?;
        put_vec(
            writer,
            &self.recent_freed_allocations,
            |writer, allocation| allocation.encode(writer),
        )
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            address: reader.u64()?,
            flags: reader.u32()?,
            existing_allocations: get_vec(reader, D3dDredAllocation::decode)?,
            recent_freed_allocations: get_vec(reader, D3dDredAllocation::decode)?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct D3dDredAllocation {
    pub name: String,
    pub allocation_type: i32,
}

impl D3dDredAllocation {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.i32(self.allocation_type);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            allocation_type: reader.i32()?,
        })
    }
}

pub fn encode_fault_report(writer: &mut Writer, report: &D3dFaultReport) -> Result<()> {
    report.encode(writer)
}

pub fn decode_fault_report(reader: &mut Reader<'_>) -> Result<D3dFaultReport> {
    D3dFaultReport::decode(reader)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DumpFileConfig {
    pub options: Option<u32>,
    pub retain: Option<bool>,
}

impl DumpFileConfig {
    pub(crate) fn encode(self, writer: &mut Writer) {
        match self.options {
            Some(options) => {
                writer.bool(true);
                writer.u32(options);
            }
            None => writer.bool(false),
        }
        match self.retain {
            Some(retain) => {
                writer.bool(true);
                writer.bool(retain);
            }
            None => writer.bool(false),
        }
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let options = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        let retain = if reader.bool()? {
            Some(reader.bool()?)
        } else {
            None
        };
        Ok(Self { options, retain })
    }

    pub fn with_options(self, options: u32) -> Self {
        Self {
            options: Some(options),
            ..self
        }
    }

    pub fn with_retain(self, retain: bool) -> Self {
        Self {
            retain: Some(retain),
            ..self
        }
    }
}
