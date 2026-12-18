use std::collections::BTreeMap;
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

pub(super) struct QueryTracker {
    pending_ends: BTreeMap<u32, u32>,
    results: Vec<md::QueryResult>,
}

impl QueryTracker {
    pub(super) fn new() -> Self {
        Self {
            pending_ends: BTreeMap::new(),
            results: Vec::new(),
        }
    }

    pub(super) fn track(&mut self, records: &[md::Record], command: &md::Command, event: u32) {
        self.track_command(records, command, event, 0);
    }

    fn track_command(
        &mut self,
        records: &[md::Record],
        command: &md::Command,
        event: u32,
        depth: u32,
    ) {
        match command {
            md::Command::BeginQuery(query) => {
                self.pending_ends.remove(&query.raw());
            }
            md::Command::EndQuery(query) => {
                self.pending_ends.insert(query.raw(), event);
            }
            md::Command::ExecuteCommandList { list, .. } if depth < 8 => {
                let Some(md::Record::CommandList {
                    list: command_list, ..
                }) = records.iter().rev().find(
                    |record| matches!(record, md::Record::CommandList { id, .. } if *id == *list),
                )
                else {
                    return;
                };
                for inner in &command_list.commands {
                    self.track_command(records, inner, event, depth + 1);
                }
            }
            _ => {}
        }
    }

    pub(super) fn complete(&mut self, query: u32, query_type: u32, data: Vec<u8>) {
        let Some(event) = self.pending_ends.remove(&query) else {
            return;
        };
        self.results.push(md::QueryResult {
            query: ObjectId::from_raw(query),
            query_type,
            event,
            data,
        });
    }

    pub(super) fn take_captured(&mut self) -> Vec<md::QueryResult> {
        std::mem::take(&mut self.results)
    }

    pub(super) fn finish(
        mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        queries: &BTreeMap<u32, LiveQuery>,
    ) -> Result<Vec<md::QueryResult>, String> {
        let pending = std::mem::take(&mut self.pending_ends);
        if !pending.is_empty() {
            self.results
                .extend(capture_pending(device, context, queries, &pending)?);
        }
        Ok(self.results)
    }
}

pub(super) fn data_size(query_type: u32) -> Option<usize> {
    match query_type {
        0 | 5 | 7 | 9 | 11 | 13 | 15 => Some(4),
        1 | 2 => Some(8),
        3 | 6 | 8 | 10 | 12 | 14 => Some(16),
        4 => Some(88),
        _ => None,
    }
}

fn written_size(query_type: u32) -> usize {
    if query_type == 3 {
        12
    } else {
        data_size(query_type).unwrap_or(0)
    }
}

pub(super) unsafe fn copy_data(
    query_type: u32,
    output: *const c_void,
    buffer_size: u32,
) -> Option<Vec<u8>> {
    let expected = data_size(query_type)?;
    let written = written_size(query_type).min(buffer_size as usize);
    if written == 0 || output.is_null() {
        return None;
    }
    let mut data = vec![0u8; expected];
    unsafe {
        std::ptr::copy_nonoverlapping(output.cast::<u8>(), data.as_mut_ptr(), written);
    }
    Some(data)
}

fn capture_pending(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    queries: &BTreeMap<u32, LiveQuery>,
    pending: &BTreeMap<u32, u32>,
) -> Result<Vec<md::QueryResult>, String> {
    let tracked: Vec<(u32, u32, usize)> = pending
        .iter()
        .filter_map(|(&id, &event)| {
            let live = queries.get(&id)?;
            let size = data_size(live.desc.query)?;
            Some((id, event, size))
        })
        .collect();
    if tracked.is_empty() {
        return Ok(Vec::new());
    }
    let mut event_query: Option<ID3D11Query> = None;
    unsafe {
        device
            .CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut event_query),
            )
            .map_err(|error| format!("Direct3D 11 capture query fence creation failed: {error}"))?;
    }
    let event_query = event_query
        .ok_or_else(|| "Direct3D 11 capture query fence returned no query".to_owned())?;
    let context_raw = Interface::as_raw(context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    let event_raw = Interface::as_raw(&event_query);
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
    let mut results = Vec::with_capacity(tracked.len());
    for (id, event, size) in tracked {
        let Some(live) = queries.get(&id) else {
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
        if live.desc.query == 3 {
            data[12..16].fill(0);
        }
        results.push(md::QueryResult {
            query: ObjectId::from_raw(id),
            query_type: live.desc.query,
            event,
            data,
        });
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_associates_results_with_end_query_events() {
        let list = ObjectId::from_raw(7);
        let records = vec![md::Record::CommandList {
            id: list,
            list: md::CommandList {
                origin: 1,
                restore_state: true,
                commands: vec![md::Command::EndQuery(ObjectId::from_raw(2))],
            },
        }];
        let mut tracker = QueryTracker::new();
        tracker.track(&records, &md::Command::BeginQuery(ObjectId::from_raw(1)), 1);
        tracker.track(&records, &md::Command::EndQuery(ObjectId::from_raw(1)), 2);
        tracker.track(&records, &md::Command::BeginQuery(ObjectId::from_raw(1)), 3);
        tracker.complete(1, 2, vec![9; 8]);
        assert!(tracker.results.is_empty());
        tracker.track(&records, &md::Command::EndQuery(ObjectId::from_raw(1)), 4);
        tracker.complete(1, 2, vec![7; 8]);
        tracker.complete(1, 2, vec![8; 8]);
        tracker.track(
            &records,
            &md::Command::ExecuteCommandList {
                list,
                restore_state: true,
            },
            5,
        );
        tracker.complete(2, 2, vec![6; 8]);
        assert_eq!(tracker.results.len(), 2);
        assert_eq!(tracker.results[0].query, ObjectId::from_raw(1));
        assert_eq!(tracker.results[0].event, 4);
        assert_eq!(tracker.results[0].data, vec![7; 8]);
        assert_eq!(tracker.results[1].query, ObjectId::from_raw(2));
        assert_eq!(tracker.results[1].event, 5);
        assert_eq!(tracker.results[1].data, vec![6; 8]);
    }
}
