use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::time::Duration;

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::Interface;

pub(super) struct LiveQuery {
    pub(super) desc: md::QueryDesc,
    pub(super) query: ID3D11Query,
}

fn data_size(query_type: u32) -> Option<usize> {
    match query_type {
        0 | 5 | 7 | 9 | 11 | 13 | 15 => Some(4),
        1 | 2 => Some(8),
        3 | 6 | 8 | 10 | 12 | 14 => Some(16),
        4 => Some(56),
        _ => None,
    }
}

pub(super) fn capture(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    queries: &BTreeMap<u32, LiveQuery>,
    ids: &BTreeSet<u32>,
) -> Result<Vec<md::QueryResult>, String> {
    let mut event: Option<ID3D11Query> = None;
    unsafe {
        device
            .CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut event),
            )
            .map_err(|error| format!("Direct3D 11 capture query fence creation failed: {error}"))?;
    }
    let event =
        event.ok_or_else(|| "Direct3D 11 capture query fence returned no query".to_owned())?;
    let context_raw = Interface::as_raw(context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    let event_raw = Interface::as_raw(&event);
    unsafe { (vtable.End)(context_raw, event_raw) };
    let mut signal = 0i32;
    loop {
        let result = unsafe {
            (vtable.GetData)(
                context_raw,
                event_raw,
                (&mut signal as *mut i32).cast::<c_void>(),
                4,
                0,
            )
        };
        if result.0 == 0 {
            break;
        }
        if result.0 == 1 {
            std::thread::sleep(Duration::from_micros(10));
            continue;
        }
        return Err(format!(
            "Direct3D 11 capture query fence failed: 0x{:08x}",
            result.0
        ));
    }
    let mut results = Vec::new();
    for id in ids {
        let Some(live) = queries.get(id) else {
            continue;
        };
        let Some(size) = data_size(live.desc.query) else {
            continue;
        };
        let mut data = vec![0u8; size];
        let result = unsafe {
            (vtable.GetData)(
                context_raw,
                Interface::as_raw(&live.query),
                data.as_mut_ptr().cast::<c_void>(),
                size as u32,
                0,
            )
        };
        if result.0 == 1 {
            continue;
        }
        if result.0 < 0 {
            return Err(format!(
                "Direct3D 11 capture query {id} GetData failed: 0x{:08x}",
                result.0
            ));
        }
        results.push(md::QueryResult {
            query: ObjectId::from_raw(*id),
            query_type: live.desc.query,
            data,
        });
    }
    Ok(results)
}
