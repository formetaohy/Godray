use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-dxdmp-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Reply {
    text: String,
    code: i32,
}

fn run_command(line: String) -> Reply {
    let mut input = line;
    input.push('\n');
    let mut output = Vec::new();
    run_session(Cursor::new(input.into_bytes()), &mut output, false).unwrap();
    let text = String::from_utf8(output).unwrap();
    let prefix = format!("{END_SENTINEL} ");
    let start = text.find(&prefix).expect("missing sentinel");
    let end = text[start + prefix.len()..]
        .find('\n')
        .map(|offset| start + prefix.len() + offset)
        .unwrap_or(text.len());
    let code = text[start + prefix.len()..end].trim().parse().unwrap();
    Reply {
        text: text[..start].to_owned(),
        code,
    }
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn section(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + payload.len());
    out.extend_from_slice(kind);
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn memory(kind: &[u8; 4], key: u64, data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(24 + data.len());
    payload.extend_from_slice(kind);
    payload.extend_from_slice(&[0u8; 4]);
    payload.extend_from_slice(&(data.len() as u64).to_le_bytes());
    payload.extend_from_slice(&key.to_le_bytes());
    payload.extend_from_slice(data);
    section(b"Memr", &payload)
}

fn wide(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for unit in text.encode_utf16().chain(std::iter::once(0)) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn ascii(text: &str) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    out.push(0);
    out
}

fn synthetic_dump() -> Vec<u8> {
    let mut out = vec![0u8; 256];
    out[..4].copy_from_slice(b"mDpG");
    put_u32(&mut out, 4, 1);
    out[8..24].copy_from_slice(&[
        0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ]);
    put_u32(&mut out, 24, 9);
    put_u64(&mut out, 28, 132_223_296_000_000_000);
    put_u32(&mut out, 36, 0);
    put_u32(&mut out, 40, 0);
    put_u32(&mut out, 44, 1234);
    put_u32(&mut out, 48, 0x55);
    put_u32(&mut out, 52, 1);

    let mut sections = Vec::new();

    let mut application = vec![0u8; 56];
    put_u64(&mut application, 0, 1);
    put_u64(&mut application, 8, 2);
    put_u64(
        &mut application,
        16,
        (12u64 << 48) | (8u64 << 32) | (1u64 << 16),
    );
    put_u64(&mut application, 24, u64::MAX);
    application[40..56].copy_from_slice(&[0x11; 16]);
    sections.push(section(b"ApDs", &application));

    let mut adapter = vec![0u8; 368];
    let mut wide_name = [0u8; 256];
    for (index, unit) in "RTX Probe".encode_utf16().enumerate() {
        wide_name[index * 2..index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    adapter[..256].copy_from_slice(&wide_name);
    put_u32(&mut adapter, 256, 0x10de);
    put_u32(&mut adapter, 260, 0x2c02);
    put_u64(&mut adapter, 272, 1024);
    put_u32(&mut adapter, 360, 0xc200);
    sections.push(section(b"AdIn", &adapter));

    let mut dred = vec![0u8; 12];
    put_u32(&mut dred, 0, 4);
    put_u32(&mut dred, 4, 7);
    put_u32(&mut dred, 8, 0x887a_0005);
    sections.push(section(b"DRIN", &dred));

    let mut breadcrumb = vec![0u8; 80];
    put_u64(&mut breadcrumb, 8, 0x1001);
    put_u64(&mut breadcrumb, 16, 0x1002);
    put_u64(&mut breadcrumb, 32, 0xdead_0001);
    put_u64(&mut breadcrumb, 40, 0xdead_0002);
    put_u32(&mut breadcrumb, 48, 2);
    put_u64(&mut breadcrumb, 56, 0x2001);
    put_u32(&mut breadcrumb, 64, 1);
    put_u32(&mut breadcrumb, 68, 1);
    put_u64(&mut breadcrumb, 72, 0x2002);
    sections.push(section(b"DRBN", &breadcrumb));

    let mut history = Vec::new();
    history.extend_from_slice(&3u32.to_le_bytes());
    history.extend_from_slice(&4u32.to_le_bytes());
    sections.push(memory(b"DCHR", 0x2001, &history));

    let mut context = vec![0u8; 16];
    put_u32(&mut context, 0, 1);
    put_u64(&mut context, 8, 0x1003);
    sections.push(memory(b"DBCC", 0x2002, &context));

    sections.push(memory(b"DRWS", 0x1001, &wide("list-wide")));
    sections.push(memory(b"DRAS", 0x1002, &ascii("queue-ascii")));
    sections.push(memory(b"DRWS", 0x1003, &wide("context-wide")));
    sections.push(memory(b"DRWS", 0x1004, &wide("shadow-map")));
    sections.push(memory(b"DRAS", 0x1005, &ascii("old-buffer")));

    let mut page_fault = vec![0u8; 16];
    put_u64(&mut page_fault, 0, 0x2000);
    put_u32(&mut page_fault, 8, 1);
    sections.push(section(b"DRPF", &page_fault));

    let mut existing = vec![0u8; 32];
    put_u64(&mut existing, 8, 0x1004);
    put_u32(&mut existing, 16, 34);
    put_u64(&mut existing, 24, 0xfeed_0001);
    sections.push(section(b"DEAN", &existing));

    let mut freed = vec![0u8; 32];
    put_u64(&mut freed, 0, 0x1005);
    put_u32(&mut freed, 16, 25);
    put_u64(&mut freed, 24, 0xfeed_0002);
    sections.push(section(b"DFAN", &freed));

    let mut journal = vec![0u8; 64];
    put_u32(&mut journal, 0, 5);
    put_u32(&mut journal, 4, 42);
    put_u32(&mut journal, 8, 1000);
    put_u64(&mut journal, 40, 0x444);
    put_u64(&mut journal, 48, 0x555);
    put_u64(&mut journal, 56, 4);
    sections.push(memory(b"D3JR", 1, &journal));

    let mut resource = vec![0u8; 128];
    put_u64(&mut resource, 0, 0x1000);
    put_u64(&mut resource, 8, 3);
    put_u64(&mut resource, 16, 0x2000);
    put_u64(&mut resource, 24, 0x3000);
    put_u64(&mut resource, 32, 0x4000);
    put_u32(&mut resource, 48, 3);
    put_u64(&mut resource, 64, 64);
    put_u32(&mut resource, 72, 64);
    resource[76..78].copy_from_slice(&1u16.to_le_bytes());
    resource[78..80].copy_from_slice(&1u16.to_le_bytes());
    put_u32(&mut resource, 80, 28);
    put_u32(&mut resource, 84, 1);
    sections.push(memory(b"DRs0", 1, &resource));

    let mut lists = vec![0u8; 32];
    put_u64(&mut lists, 0, 0x5000);
    put_u64(&mut lists, 8, 5);
    put_u32(&mut lists, 24, 0);
    sections.push(memory(b"DCL0", 1, &lists));

    sections.push(memory(b"WSTR", 1, &wide("Game.exe")));
    sections.push(memory(b"WSTR", 2, &wide("Game")));
    sections.push(memory(b"WSTR", 3, &wide("target")));
    sections.push(memory(b"WSTR", 4, &wide("late submission")));
    sections.push(memory(b"WSTR", 5, &wide("main-list")));

    for item in sections {
        out.extend_from_slice(&item);
    }
    out
}

fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

#[test]
fn fault_reads_directx_dump_text_and_json() {
    let directory = TempDir::new("fault");
    let path = directory.path().join("crash.dxdmp");
    std::fs::write(&path, synthetic_dump()).unwrap();
    let command = format!("fault {}", quoted(&path));
    let reply = run_command(command);
    assert_eq!(reply.code, 0, "{}", reply.text);
    let text = reply.text;
    for needle in [
        "dump version=1 guid=00112233-4455-6677-8899-aabbccddeeff deviceError=9 description=page-fault",
        "dump-section index=0 kind=ApDs",
        "dump-application exe=Game.exe name=Game version=12.8.1.0 engine=- engineVersion=0.0.0.0",
        "dump-adapter name=\"RTX Probe\" vendorId=0x10de deviceId=0x2c02",
        "dump-dred version=4(1.3) deviceState=page-fault reason=0x887a0005 description=dxgi-error-device-removed",
        "fault index=0 frame=- operation=DxDump reason=0x887a0005 description=dxgi-error-device-removed deviceState=page-fault breadcrumbs=1 pageFault=true",
        "fault-breadcrumb fault=0 index=0 commandList=list-wide commandQueue=queue-ascii count=2 last=1 operations=3,4",
        "fault-breadcrumb-context fault=0 breadcrumb=0 index=0 breadcrumbIndex=1 context=context-wide",
        "fault-page-fault fault=0 address=0x2000 flags=0x1 existing=1 recentFreed=1",
        "fault-allocation fault=0 kind=existing index=0 type=resource name=shadow-map",
        "fault-allocation fault=0 kind=recentFreed index=0 type=heap name=old-buffer",
        "dump-journal index=0 code=5 thread=42 tick=1000",
        "message=\"late submission\"",
        "dump-resource index=0 address=0x1000 name=target ddiHandle=0x2000 gpuVirtualAddress=0x3000 heapAddress=0x4000 heapType=placed dimension=texture2d width=64 height=64",
        "dump-command-list index=0 address=0x5000 name=main-list ddiHandle=0x0 type=direct nodeMask=0x0",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }

    let reply = run_command(format!("fault {} --json", quoted(&path)));
    assert_eq!(reply.code, 0, "{}", reply.text);
    let parsed: serde_json::Value = serde_json::from_str(&reply.text).unwrap();
    assert_eq!(parsed["header"]["version"], 1);
    assert_eq!(
        parsed["header"]["guid"],
        "00112233-4455-6677-8899-aabbccddeeff"
    );
    assert_eq!(parsed["header"]["device_error_code"], 9);
    assert_eq!(parsed["header"]["device_error_name"], "page-fault");
    assert_eq!(parsed["header"]["creation_unix_seconds"], 1_577_856_000u64);
    assert_eq!(parsed["application"]["name"], "Game");
    assert_eq!(parsed["application"]["version"], "12.8.1.0");
    assert_eq!(parsed["adapter"]["name"], "RTX Probe");
    assert_eq!(parsed["adapter"]["minimum_feature_level"], 0xc200);
    assert_eq!(parsed["faults"][0]["operation"], "DxDump");
    assert_eq!(
        parsed["faults"][0]["reason_name"],
        "dxgi-error-device-removed"
    );
    assert_eq!(parsed["faults"][0]["device_state_name"], "page-fault");
    assert_eq!(
        parsed["faults"][0]["breadcrumbs"][0]["command_list"],
        "list-wide"
    );
    assert_eq!(
        parsed["faults"][0]["breadcrumbs"][0]["operations"],
        serde_json::json!([3, 4])
    );
    assert_eq!(parsed["faults"][0]["page_fault"]["address"], 0x2000);
    assert_eq!(
        parsed["faults"][0]["page_fault"]["existing_allocations"][0]["name"],
        "shadow-map"
    );
    assert_eq!(
        parsed["faults"][0]["page_fault"]["recent_freed_allocations"][0]["name"],
        "old-buffer"
    );
    assert_eq!(parsed["journal"][0]["message"], "late submission");
    assert_eq!(parsed["objects"]["resources"][0]["name"], "target");
    assert_eq!(
        parsed["objects"]["resources"][0]["format"],
        "R8G8B8A8_UNORM"
    );
    assert_eq!(
        parsed["objects"]["command_lists"][0]["list_type_name"],
        "direct"
    );
    assert_eq!(parsed["sections"][0]["kind"], "ApDs");
    assert!(parsed["sections"].as_array().unwrap().len() > 10);
}

#[test]
fn fault_reports_malformed_directx_dump_errors() {
    let directory = TempDir::new("invalid");
    let path = directory.path().join("broken.dxdmp");
    std::fs::write(&path, b"mDpG").unwrap();
    let reply = run_command(format!("fault {}", quoted(&path)));
    assert_eq!(reply.code, 1, "{}", reply.text);
    assert!(
        reply
            .text
            .contains("dump header is 4 byte(s), shorter than 256 bytes"),
        "{}",
        reply.text
    );
}
