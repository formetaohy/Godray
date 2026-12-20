use lampas_model::direct3d::{
    D3dAutoBreadcrumb, D3dDebugMessage, D3dDredAllocation, D3dFaultReport, D3dPageFault,
};
use serde::Serialize;

use crate::adapter::format::quote;

const S_OK: i32 = 0;
const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005_u32 as i32;
const DXGI_ERROR_DEVICE_HUNG: i32 = 0x887A_0006_u32 as i32;
const DXGI_ERROR_DEVICE_RESET: i32 = 0x887A_0007_u32 as i32;
const DXGI_ERROR_DRIVER_INTERNAL_ERROR: i32 = 0x887A_0020_u32 as i32;
const DXGI_ERROR_INVALID_CALL: i32 = 0x887A_0001_u32 as i32;
const DXGI_ERROR_OUT_OF_MEMORY: i32 = 0x887A_0002_u32 as i32;
const DXGI_ERROR_WAS_STILL_DRAWING: i32 = 0x887A_0003_u32 as i32;
const ERROR_DEVICE_REMOVED: i32 = 0x8007_00EA_u32 as i32;

pub(crate) fn reason_name(reason: i32) -> &'static str {
    match reason {
        S_OK => "s-ok",
        DXGI_ERROR_DEVICE_REMOVED => "dxgi-error-device-removed",
        DXGI_ERROR_DEVICE_HUNG => "dxgi-error-device-hung",
        DXGI_ERROR_DEVICE_RESET => "dxgi-error-device-reset",
        DXGI_ERROR_DRIVER_INTERNAL_ERROR => "dxgi-error-driver-internal-error",
        DXGI_ERROR_INVALID_CALL => "dxgi-error-invalid-call",
        DXGI_ERROR_OUT_OF_MEMORY => "dxgi-error-out-of-memory",
        DXGI_ERROR_WAS_STILL_DRAWING => "dxgi-error-was-still-drawing",
        ERROR_DEVICE_REMOVED => "error-device-removed",
        _ => "unknown",
    }
}

pub(crate) fn device_state_name(state: u32) -> &'static str {
    match state {
        3 => "hung",
        6 => "fault",
        7 => "page-fault",
        _ => "unknown",
    }
}

fn allocation_type_name(value: i32) -> &'static str {
    match value {
        19 => "command-queue",
        20 => "command-allocator",
        21 => "pipeline-state",
        22 => "command-list",
        23 => "fence",
        24 => "descriptor-heap",
        25 => "heap",
        27 => "query-heap",
        28 => "command-signature",
        29 => "pipeline-library",
        30 => "video-decoder",
        32 => "video-processor",
        34 => "resource",
        35 => "pass",
        36 => "cryptosession",
        37 => "cryptosessionpolicy",
        38 => "protected-resource-session",
        39 => "video-decoder-heap",
        40 => "command-pool",
        41 => "command-recorder",
        42 => "state-object",
        43 => "metacommand",
        44 => "scheduling-group",
        45 => "video-motion-estimator",
        46 => "video-motion-vector-heap",
        47 => "video-extension-command",
        48 => "video-encoder",
        49 => "video-encoder-heap",
        _ => "unknown",
    }
}

fn breadcrumb_line(out: &mut String, fault: usize, index: usize, breadcrumb: &D3dAutoBreadcrumb) {
    out.push_str(&format!(
        "fault-breadcrumb fault={fault} index={index} commandList={} commandQueue={} count={} last={} operations={}\n",
        quote(&breadcrumb.command_list),
        quote(&breadcrumb.command_queue),
        breadcrumb.breadcrumb_count,
        breadcrumb
            .last_breadcrumb
            .map_or_else(|| "-".to_owned(), |value| value.to_string()),
        breadcrumb
            .operations
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    ));
}

fn allocation_line(
    out: &mut String,
    fault: usize,
    kind: &str,
    index: usize,
    allocation: &D3dDredAllocation,
) {
    out.push_str(&format!(
        "fault-allocation fault={fault} kind={kind} index={index} type={} name={}\n",
        allocation_type_name(allocation.allocation_type),
        quote(&allocation.name)
    ));
}

pub fn debug_message_severity(value: u32) -> &'static str {
    match value {
        0 => "corruption",
        1 => "error",
        2 => "warning",
        3 => "info",
        4 => "message",
        _ => "unknown",
    }
}

pub fn debug_message_line(out: &mut String, prefix: &str, index: usize, message: &D3dDebugMessage) {
    out.push_str(&format!(
        "{prefix} index={index} frame={} event={} severity={} category={} id={} message={}\n",
        message
            .frame
            .map_or_else(|| "-".to_owned(), |frame| frame.to_string()),
        message
            .event
            .map_or_else(|| "-".to_owned(), |event| event.to_string()),
        debug_message_severity(message.severity),
        message.category,
        message.id,
        quote(&message.description)
    ));
}

pub fn debug_messages_text(messages: &[D3dDebugMessage]) -> String {
    let mut out = format!("debugMessages {}\n", messages.len());
    for (index, message) in messages.iter().enumerate() {
        debug_message_line(&mut out, "debug-message", index, message);
    }
    out
}

pub fn fault_report_text(reports: &[D3dFaultReport]) -> String {
    let mut out = format!("faults {}\n", reports.len());
    for (fault, report) in reports.iter().enumerate() {
        out.push_str(&format!(
            "fault index={fault} frame={} operation={} reason=0x{:08x} description={} deviceState={} breadcrumbs={} pageFault={}",
            report
                .frame
                .map_or_else(|| "-".to_owned(), |frame| frame.to_string()),
            quote(&report.operation),
            report.reason as u32,
            reason_name(report.reason),
            device_state_name(report.device_state),
            report.breadcrumbs.len(),
            report.page_fault.is_some()
        ));
        if let Some(event) = report.event {
            out.push_str(&format!(" event={event}"));
        }
        out.push('\n');
        for (index, breadcrumb) in report.breadcrumbs.iter().enumerate() {
            breadcrumb_line(&mut out, fault, index, breadcrumb);
        }
        for (index, frame) in report.call_stack.frames.iter().enumerate() {
            out.push_str(&format!(
                "fault-stack fault={fault} index={index} module={} offset=0x{:x}\n",
                quote(&frame.module),
                frame.offset
            ));
        }
        if let Some(page_fault) = &report.page_fault {
            out.push_str(&format!(
                "fault-page-fault fault={fault} address=0x{:x} flags=0x{:x} existing={} recentFreed={}\n",
                page_fault.address,
                page_fault.flags,
                page_fault.existing_allocations.len(),
                page_fault.recent_freed_allocations.len()
            ));
            for (index, allocation) in page_fault.existing_allocations.iter().enumerate() {
                allocation_line(&mut out, fault, "existing", index, allocation);
            }
            for (index, allocation) in page_fault.recent_freed_allocations.iter().enumerate() {
                allocation_line(&mut out, fault, "recentFreed", index, allocation);
            }
        }
        for (index, message) in report.debug_messages.iter().enumerate() {
            debug_message_line(
                &mut out,
                &format!("fault-debug fault={fault}"),
                index,
                message,
            );
        }
    }
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct FaultsView {
    pub faults: Vec<FaultReportView>,
    pub debug_messages: Vec<DebugMessageView>,
    pub contexts: Vec<FaultContextView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FaultReportView {
    pub index: usize,
    pub frame: Option<u32>,
    pub event: Option<u32>,
    pub operation: String,
    pub reason: u32,
    pub reason_name: &'static str,
    pub device_state: u32,
    pub device_state_name: &'static str,
    pub breadcrumbs: Vec<BreadcrumbView>,
    pub call_stack: Vec<StackFrameView>,
    pub page_fault: Option<PageFaultView>,
    pub debug_messages: Vec<DebugMessageView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BreadcrumbView {
    pub command_list: String,
    pub command_queue: String,
    pub breadcrumb_count: u32,
    pub last_breadcrumb: Option<u32>,
    pub operations: Vec<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StackFrameView {
    pub module: String,
    pub offset: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct PageFaultView {
    pub address: u64,
    pub flags: u32,
    pub existing_allocations: Vec<AllocationView>,
    pub recent_freed_allocations: Vec<AllocationView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AllocationView {
    pub index: usize,
    pub allocation_type: i32,
    pub allocation_type_name: &'static str,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DebugMessageView {
    pub index: usize,
    pub frame: Option<u32>,
    pub event: Option<u32>,
    pub severity: u32,
    pub severity_name: &'static str,
    pub category: u32,
    pub id: u32,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct FaultContextView {
    pub fault: usize,
    pub frame: u32,
    pub event: u32,
    pub command: String,
    pub render_targets: Vec<u32>,
    pub depth: Option<u32>,
}

fn stack_frames(frames: &[lampas_core::StackFrame]) -> Vec<StackFrameView> {
    frames
        .iter()
        .map(|frame| StackFrameView {
            module: frame.module.clone(),
            offset: frame.offset,
        })
        .collect()
}

fn allocation_views(allocations: &[D3dDredAllocation]) -> Vec<AllocationView> {
    allocations
        .iter()
        .enumerate()
        .map(|(index, allocation)| AllocationView {
            index,
            allocation_type: allocation.allocation_type,
            allocation_type_name: allocation_type_name(allocation.allocation_type),
            name: allocation.name.clone(),
        })
        .collect()
}

fn page_fault_view(page_fault: &D3dPageFault) -> PageFaultView {
    PageFaultView {
        address: page_fault.address,
        flags: page_fault.flags,
        existing_allocations: allocation_views(&page_fault.existing_allocations),
        recent_freed_allocations: allocation_views(&page_fault.recent_freed_allocations),
    }
}

pub fn debug_message_views(messages: &[D3dDebugMessage]) -> Vec<DebugMessageView> {
    messages
        .iter()
        .enumerate()
        .map(|(index, message)| DebugMessageView {
            index,
            frame: message.frame,
            event: message.event,
            severity: message.severity,
            severity_name: debug_message_severity(message.severity),
            category: message.category,
            id: message.id,
            message: message.description.clone(),
        })
        .collect()
}

pub fn fault_view(reports: &[D3dFaultReport]) -> FaultsView {
    let faults = reports
        .iter()
        .enumerate()
        .map(|(index, report)| FaultReportView {
            index,
            frame: report.frame,
            event: report.event,
            operation: report.operation.clone(),
            reason: report.reason as u32,
            reason_name: reason_name(report.reason),
            device_state: report.device_state,
            device_state_name: device_state_name(report.device_state),
            breadcrumbs: report
                .breadcrumbs
                .iter()
                .map(|breadcrumb| BreadcrumbView {
                    command_list: breadcrumb.command_list.clone(),
                    command_queue: breadcrumb.command_queue.clone(),
                    breadcrumb_count: breadcrumb.breadcrumb_count,
                    last_breadcrumb: breadcrumb.last_breadcrumb,
                    operations: breadcrumb.operations.clone(),
                })
                .collect(),
            call_stack: stack_frames(&report.call_stack.frames),
            page_fault: report.page_fault.as_ref().map(page_fault_view),
            debug_messages: debug_message_views(&report.debug_messages),
        })
        .collect();
    FaultsView {
        faults,
        debug_messages: Vec::new(),
        contexts: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::direct3d::{D3dDredAllocation, D3dPageFault};

    #[test]
    fn fault_report_text_lists_dred_breadcrumbs_and_page_fault_allocations() {
        let reports = vec![D3dFaultReport {
            frame: Some(2),
            event: None,
            operation: "GetDeviceRemovedReason".to_owned(),
            reason: 0x887A_0005_u32 as i32,
            device_state: 7,
            breadcrumbs: vec![D3dAutoBreadcrumb {
                command_list: "list".to_owned(),
                command_queue: "queue".to_owned(),
                breadcrumb_count: 2,
                last_breadcrumb: Some(1),
                operations: vec![3, 4],
            }],
            page_fault: Some(D3dPageFault {
                address: 0x1000,
                flags: 1,
                existing_allocations: vec![D3dDredAllocation {
                    name: "buffer".to_owned(),
                    allocation_type: 34,
                }],
                recent_freed_allocations: vec![D3dDredAllocation {
                    name: "old".to_owned(),
                    allocation_type: 25,
                }],
            }),
            debug_messages: Vec::new(),
            call_stack: lampas_core::CallStack {
                frames: vec![lampas_core::StackFrame {
                    module: "probe.exe".to_owned(),
                    offset: 0x8800,
                }],
            },
        }];
        let text = fault_report_text(&reports);
        assert!(text.starts_with("faults 1\n"));
        assert!(text.contains(
            "fault index=0 frame=2 operation=GetDeviceRemovedReason reason=0x887a0005 description=dxgi-error-device-removed deviceState=page-fault breadcrumbs=1 pageFault=true"
        ));
        assert!(text.contains(
            "fault-breadcrumb fault=0 index=0 commandList=list commandQueue=queue count=2 last=1 operations=3,4"
        ));
        assert!(text.contains(
            "fault-page-fault fault=0 address=0x1000 flags=0x1 existing=1 recentFreed=1"
        ));
        assert!(
            text.contains(
                "fault-allocation fault=0 kind=existing index=0 type=resource name=buffer"
            )
        );
        assert!(
            text.contains("fault-allocation fault=0 kind=recentFreed index=0 type=heap name=old")
        );
        assert!(text.contains("fault-stack fault=0 index=0 module=probe.exe offset=0x8800"));
        assert_eq!(fault_report_text(&[]), "faults 0\n");
    }
}
