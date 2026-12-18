use std::ffi::c_void;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::*;
use windows::core::Interface;

use crate::file::Error;

use super::replay::windows_error;

pub(super) struct QueryEndGuard {
    context: ID3D11DeviceContext,
    query: ID3D11Query,
}

impl Drop for QueryEndGuard {
    fn drop(&mut self) {
        let context_raw = Interface::as_raw(&self.context);
        let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
        unsafe { (vtable.End)(context_raw, Interface::as_raw(&self.query)) };
    }
}

pub(super) fn end_query_guard(context: &ID3D11DeviceContext, query: &ID3D11Query) -> QueryEndGuard {
    QueryEndGuard {
        context: context.clone(),
        query: query.clone(),
    }
}

pub(super) fn begin_query_guard(
    context: &ID3D11DeviceContext,
    query: &ID3D11Query,
) -> QueryEndGuard {
    let context_raw = Interface::as_raw(context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    unsafe { (vtable.Begin)(context_raw, Interface::as_raw(query)) };
    end_query_guard(context, query)
}

pub(super) fn create_query(
    device: &ID3D11Device,
    query: D3D11_QUERY,
    purpose: &str,
) -> Result<ID3D11Query, Error> {
    let mut out: Option<ID3D11Query> = None;
    unsafe {
        device
            .CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: query,
                    MiscFlags: 0,
                },
                Some(&mut out),
            )
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 {purpose} query creation failed: {error}"
                ))
            })?;
    }
    out.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 {purpose} query creation returned no query"
        ))
    })
}

pub(super) fn wait_query<T: Default>(
    context: &ID3D11DeviceContext,
    query: &ID3D11Query,
    purpose: &str,
) -> Result<T, Error> {
    let context_raw = Interface::as_raw(context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    let mut data = T::default();
    let size = u32::try_from(std::mem::size_of::<T>())
        .map_err(|_| windows_error(format!("Direct3D 11 {purpose} query size exceeds u32")))?;
    loop {
        let result = unsafe {
            (vtable.GetData)(
                context_raw,
                Interface::as_raw(query),
                (&mut data as *mut T).cast::<c_void>(),
                size,
                0,
            )
        };
        if result.0 == 0 {
            return Ok(data);
        }
        if result.0 == 1 {
            std::thread::sleep(Duration::from_micros(10));
            continue;
        }
        return Err(windows_error(format!(
            "Direct3D 11 {purpose} query failed: 0x{:08x}",
            result.0
        )));
    }
}

pub(super) fn flush_context(context: &ID3D11DeviceContext) {
    let raw = Interface::as_raw(context);
    let vtable = unsafe { &**(raw as *const *const ID3D11DeviceContext_Vtbl) };
    unsafe { (vtable.Flush)(raw) };
}
