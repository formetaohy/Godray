use godray_model::vulkan::fault::{QUERY_EXT_INFO, QUERY_KHR_DEBUG_INFO, QUERY_KHR_REPORTS};
use godray_model::vulkan::{DeviceFaultEvent, FaultAddress, FaultReport, FaultVendorInfo};
use godray_vulkan::frame::Capture;
use serde::Serialize;

use crate::adapter::format::quote;

pub(crate) fn result_name(value: i32) -> &'static str {
    match value {
        0 => "success",
        1 => "not-ready",
        2 => "timeout",
        3 => "event-set",
        4 => "event-reset",
        5 => "incomplete",
        -1 => "error-out-of-host-memory",
        -2 => "error-out-of-device-memory",
        -3 => "error-initialization-failed",
        -4 => "error-device-lost",
        -5 => "error-memory-map-failed",
        -6 => "error-layer-not-present",
        -7 => "error-extension-not-present",
        -8 => "error-feature-not-present",
        -9 => "error-incompatible-driver",
        -10 => "error-too-many-objects",
        -11 => "error-out-of-date",
        -12 => "error-incompatible-device",
        -1000208000 => "error-present-timing-queue-full",
        _ => "error-unknown",
    }
}

fn query_name(value: u32) -> &'static str {
    match value {
        QUERY_EXT_INFO => "ext-info",
        QUERY_KHR_REPORTS => "khr-reports",
        QUERY_KHR_DEBUG_INFO => "khr-debug-info",
        _ => "unknown",
    }
}

fn address_type_name(value: u32) -> &'static str {
    match value {
        0 => "none",
        1 => "read-invalid",
        2 => "write-invalid",
        3 => "execute-invalid",
        4 => "instruction-pointer-unknown",
        5 => "instruction-pointer-invalid",
        6 => "instruction-pointer-fault",
        _ => "unknown",
    }
}

pub fn abort_messages(data: &[u8]) -> Vec<&[u8]> {
    godray_shader::abort::messages(data)
}

fn address_line(out: &mut String, prefix: &str, index: usize, address: &FaultAddress) {
    out.push_str(&format!(
        "{prefix} index={index} type={} reported=0x{:x} precision=0x{:x}\n",
        address_type_name(address.address_type),
        address.reported_address,
        address.address_precision
    ));
}

fn event_text(out: &mut String, index: usize, event: &DeviceFaultEvent) {
    out.push_str(&format!(
        "fault index={index} query={} result={} description={}",
        query_name(event.query),
        result_name(event.result),
        quote(&event.description)
    ));
    if event.query == QUERY_KHR_REPORTS {
        out.push_str(&format!(
            " timeout={} reports={}",
            event.timeout,
            event.reports.len()
        ));
    }
    if event.query == QUERY_EXT_INFO {
        out.push_str(&format!(
            " addresses={} vendors={} vendor-binary={}",
            event.address_infos.len(),
            event.vendor_infos.len(),
            event.vendor_binary.len()
        ));
    }
    if event.query == QUERY_KHR_DEBUG_INFO {
        out.push_str(&format!(
            " vendor-binary={} abort-message={}",
            event.vendor_binary.len(),
            event.abort_message.len()
        ));
    }
    out.push('\n');
    for (position, address) in event.address_infos.iter().enumerate() {
        address_line(
            out,
            &format!("fault-address fault={index}"),
            position,
            address,
        );
    }
    for (position, vendor) in event.vendor_infos.iter().enumerate() {
        out.push_str(&format!(
            "fault-vendor fault={index} index={position} code=0x{:x} data=0x{:x} description={}\n",
            vendor.vendor_fault_code,
            vendor.vendor_fault_data,
            quote(&vendor.description)
        ));
    }
    for (position, report) in event.reports.iter().enumerate() {
        out.push_str(&format!(
            "fault-report fault={index} index={position} group={} flags=0x{:x} description={}\n",
            report.group_id,
            report.flags,
            quote(&report.description)
        ));
        let prefix = format!("fault-report-address fault={index} report={position}");
        if report.fault_address.address_type != 0 || report.fault_address.reported_address != 0 {
            address_line(out, &prefix, 0, &report.fault_address);
        }
        if report.instruction_address.address_type != 0
            || report.instruction_address.reported_address != 0
        {
            address_line(out, &prefix, 1, &report.instruction_address);
        }
        if !report.vendor_info.description.is_empty()
            || report.vendor_info.vendor_fault_code != 0
            || report.vendor_info.vendor_fault_data != 0
        {
            out.push_str(&format!(
                "fault-report-vendor fault={index} report={position} code=0x{:x} data=0x{:x} description={}\n",
                report.vendor_info.vendor_fault_code,
                report.vendor_info.vendor_fault_data,
                quote(&report.vendor_info.description)
            ));
        }
    }
    for (position, message) in abort_messages(&event.abort_message).iter().enumerate() {
        let text = godray_shader::abort::format(message);
        out.push_str(&format!(
            "abort-message fault={index} index={position} bytes={} text={}\n",
            message.len(),
            quote(&text)
        ));
    }
    for (position, frame) in event.call_stack.frames.iter().enumerate() {
        out.push_str(&format!(
            "fault-stack fault={index} index={position} module={} offset=0x{:x}\n",
            quote(&frame.module),
            frame.offset
        ));
    }
}

pub fn fault_text(capture: &Capture) -> String {
    let mut out = format!("faults {}\n", capture.device_faults.len());
    for (index, event) in capture.device_faults.iter().enumerate() {
        event_text(&mut out, index, event);
    }
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct FaultsView {
    pub faults: Vec<FaultEventView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FaultEventView {
    pub index: usize,
    pub query: u32,
    pub query_name: &'static str,
    pub result: i32,
    pub result_name: &'static str,
    pub timeout: u64,
    pub description: String,
    pub addresses: Vec<AddressView>,
    pub vendors: Vec<VendorView>,
    pub reports: Vec<FaultReportView>,
    pub vendor_binary_bytes: usize,
    pub abort_messages: Vec<AbortMessageView>,
    pub call_stack: Vec<StackFrameView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AddressView {
    pub index: usize,
    pub address_type: u32,
    pub address_type_name: &'static str,
    pub reported_address: u64,
    pub precision: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct VendorView {
    pub index: usize,
    pub code: u64,
    pub data: u64,
    pub description: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct FaultReportView {
    pub index: usize,
    pub group_id: u64,
    pub flags: u32,
    pub description: String,
    pub fault_address: Option<AddressView>,
    pub instruction_address: Option<AddressView>,
    pub vendor: Option<VendorView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AbortMessageView {
    pub index: usize,
    pub bytes: usize,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct StackFrameView {
    pub index: usize,
    pub module: String,
    pub offset: u64,
}

fn address_view(index: usize, address: &FaultAddress) -> AddressView {
    AddressView {
        index,
        address_type: address.address_type,
        address_type_name: address_type_name(address.address_type),
        reported_address: address.reported_address,
        precision: address.address_precision,
    }
}

fn vendor_view(index: usize, vendor: &FaultVendorInfo) -> VendorView {
    VendorView {
        index,
        code: vendor.vendor_fault_code,
        data: vendor.vendor_fault_data,
        description: vendor.description.clone(),
    }
}

fn nonzero_address(address: &FaultAddress) -> bool {
    address.address_type != 0 || address.reported_address != 0
}

fn nonzero_vendor(vendor: &FaultVendorInfo) -> bool {
    !vendor.description.is_empty() || vendor.vendor_fault_code != 0 || vendor.vendor_fault_data != 0
}

fn fault_report_view(index: usize, report: &FaultReport) -> FaultReportView {
    FaultReportView {
        index,
        group_id: report.group_id,
        flags: report.flags,
        description: report.description.clone(),
        fault_address: nonzero_address(&report.fault_address)
            .then(|| address_view(0, &report.fault_address)),
        instruction_address: nonzero_address(&report.instruction_address)
            .then(|| address_view(1, &report.instruction_address)),
        vendor: nonzero_vendor(&report.vendor_info).then(|| vendor_view(0, &report.vendor_info)),
    }
}

pub fn fault_view(capture: &Capture) -> FaultsView {
    let faults = capture
        .device_faults
        .iter()
        .enumerate()
        .map(|(index, event)| FaultEventView {
            index,
            query: event.query,
            query_name: query_name(event.query),
            result: event.result,
            result_name: result_name(event.result),
            timeout: event.timeout,
            description: event.description.clone(),
            addresses: event
                .address_infos
                .iter()
                .enumerate()
                .map(|(index, address)| address_view(index, address))
                .collect(),
            vendors: event
                .vendor_infos
                .iter()
                .enumerate()
                .map(|(index, vendor)| vendor_view(index, vendor))
                .collect(),
            reports: event
                .reports
                .iter()
                .enumerate()
                .map(|(index, report)| fault_report_view(index, report))
                .collect(),
            vendor_binary_bytes: event.vendor_binary.len(),
            abort_messages: abort_messages(&event.abort_message)
                .iter()
                .enumerate()
                .map(|(index, message)| AbortMessageView {
                    index,
                    bytes: message.len(),
                    text: godray_shader::abort::format(message),
                })
                .collect(),
            call_stack: event
                .call_stack
                .frames
                .iter()
                .enumerate()
                .map(|(index, frame)| StackFrameView {
                    index,
                    module: frame.module.clone(),
                    offset: frame.offset,
                })
                .collect(),
        })
        .collect();
    FaultsView { faults }
}
