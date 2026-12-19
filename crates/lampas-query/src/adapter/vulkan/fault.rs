use lampas_frame::Capture;
use lampas_model::vulkan::fault::{QUERY_EXT_INFO, QUERY_KHR_DEBUG_INFO, QUERY_KHR_REPORTS};
use lampas_model::vulkan::{DeviceFaultEvent, FaultAddress, FaultReport, FaultVendorInfo};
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
    lampas_shader::abort::messages(data)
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
        let text = lampas_shader::abort::format(message);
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
                    text: lampas_shader::abort::format(message),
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

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::GraphicsApi;
    use lampas_model::vulkan::fault::{
        DeviceFaultEvent, FaultAddress, FaultReport, FaultVendorInfo,
    };

    #[test]
    fn abort_messages_parse_aligned_pairs() {
        let mut data = Vec::new();
        data.extend_from_slice(&3u64.to_le_bytes());
        data.extend_from_slice(b"abc");
        data.extend_from_slice(&[0; 5]);
        data.extend_from_slice(&2u64.to_le_bytes());
        data.extend_from_slice(b"hi");
        data.extend_from_slice(&[0; 6]);
        assert_eq!(abort_messages(&data), vec![&b"abc"[..], &b"hi"[..]]);
        assert!(abort_messages(&[1, 2, 3]).is_empty());
        let mut truncated = 5u64.to_le_bytes().to_vec();
        truncated.extend_from_slice(b"x");
        assert!(abort_messages(&truncated).is_empty());
    }

    #[test]
    fn fault_text_lists_reports_addresses_vendors_and_abort_messages() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let mut abort = Vec::new();
        abort.extend_from_slice(&4u64.to_le_bytes());
        abort.extend_from_slice(b"fail");
        capture.device_faults.push(DeviceFaultEvent {
            query: QUERY_EXT_INFO,
            result: 0,
            timeout: 0,
            description: "gpu page fault".to_owned(),
            address_infos: vec![FaultAddress {
                address_type: 1,
                reported_address: 0x1000,
                address_precision: 0x100,
            }],
            vendor_infos: vec![FaultVendorInfo {
                description: "vendor".to_owned(),
                vendor_fault_code: 7,
                vendor_fault_data: 8,
            }],
            reports: Vec::new(),
            vendor_binary: vec![1, 2, 3],
            abort_message: Vec::new(),
            call_stack: lampas_core::CallStack {
                frames: vec![lampas_core::StackFrame {
                    module: "probe.exe".to_owned(),
                    offset: 0x9900,
                }],
            },
        });
        capture.device_faults.push(DeviceFaultEvent {
            query: QUERY_KHR_REPORTS,
            result: 0,
            timeout: 5,
            reports: vec![FaultReport {
                flags: 0x0c,
                group_id: 9,
                description: "khr".to_owned(),
                fault_address: FaultAddress {
                    address_type: 2,
                    reported_address: 0x20,
                    address_precision: 0x10,
                },
                instruction_address: FaultAddress::default(),
                vendor_info: FaultVendorInfo {
                    description: "v".to_owned(),
                    vendor_fault_code: 1,
                    vendor_fault_data: 2,
                },
            }],
            ..Default::default()
        });
        capture.device_faults.push(DeviceFaultEvent {
            query: QUERY_KHR_DEBUG_INFO,
            result: 5,
            abort_message: abort,
            vendor_binary: vec![9],
            ..Default::default()
        });
        let text = fault_text(&capture);
        assert!(text.starts_with("faults 3\n"));
        assert!(text.contains(
            "fault index=0 query=ext-info result=success description=\"gpu page fault\" addresses=1 vendors=1 vendor-binary=3"
        ));
        assert!(text.contains(
            "fault-address fault=0 index=0 type=read-invalid reported=0x1000 precision=0x100"
        ));
        assert!(text.contains("fault-vendor fault=0 index=0 code=0x7 data=0x8 description=vendor"));
        assert!(text.contains(
            "fault index=1 query=khr-reports result=success description=- timeout=5 reports=1"
        ));
        assert!(text.contains("fault-report fault=1 index=0 group=9 flags=0xc description=khr"));
        assert!(
            text.contains("fault-report-vendor fault=1 report=0 code=0x1 data=0x2 description=v")
        );
        assert!(text.contains(
            "fault index=2 query=khr-debug-info result=incomplete description=- vendor-binary=1 abort-message=12"
        ));
        assert!(text.contains("abort-message fault=2 index=0 bytes=4 text=fail"));
        assert!(text.contains("fault-stack fault=0 index=0 module=probe.exe offset=0x9900"));
        assert_eq!(
            fault_text(&Capture::blank(GraphicsApi::Vulkan)),
            "faults 0\n"
        );
    }

    #[test]
    fn fault_text_decodes_printf_style_abort_messages() {
        let mut payload = b"bad index: %u at %f".to_vec();
        payload.push(0);
        while !payload.len().is_multiple_of(4) {
            payload.push(0);
        }
        payload.extend_from_slice(&7u32.to_le_bytes());
        payload.extend_from_slice(&2.5f32.to_bits().to_le_bytes());
        let mut data = Vec::new();
        data.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        data.extend_from_slice(&payload);
        while !data.len().is_multiple_of(8) {
            data.push(0);
        }
        data.extend_from_slice(&4u64.to_le_bytes());
        data.extend_from_slice(b"done");
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture.device_faults.push(DeviceFaultEvent {
            query: QUERY_KHR_DEBUG_INFO,
            result: 0,
            abort_message: data,
            ..Default::default()
        });
        let text = fault_text(&capture);
        assert!(
            text.contains(
                "abort-message fault=0 index=0 bytes=28 text=\"bad index: 7 at 2.500000\""
            ),
            "{text}"
        );
        assert!(
            text.contains("abort-message fault=0 index=1 bytes=4 text=done"),
            "{text}"
        );
    }
}
