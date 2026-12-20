use super::*;

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn put_wide(bytes: &mut [u8], offset: usize, text: &str) {
    let mut cursor = offset;
    for unit in text.encode_utf16() {
        put_u16(bytes, cursor, unit);
        cursor += 2;
    }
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

fn base_header() -> Vec<u8> {
    let mut out = vec![0u8; HEADER_SIZE];
    out[..4].copy_from_slice(b"mDpG");
    put_u32(&mut out, 4, 1);
    let guid = [
        0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ];
    out[8..24].copy_from_slice(&guid);
    put_u32(&mut out, 24, 7);
    put_u64(&mut out, 28, 132_223_296_000_000_000);
    put_u32(&mut out, 36, 1);
    put_u32(&mut out, 40, 1);
    put_u32(&mut out, 44, 4242);
    put_u32(&mut out, 48, 0x77);
    put_u32(&mut out, 52, 9);
    out
}

fn assemble(sections: &[Vec<u8>]) -> Vec<u8> {
    let mut out = base_header();
    for item in sections {
        out.extend_from_slice(item);
    }
    out
}

fn version_number(major: u16, minor: u16, build: u16, revision: u16) -> u64 {
    (u64::from(major) << 48)
        | (u64::from(minor) << 32)
        | (u64::from(build) << 16)
        | u64::from(revision)
}

fn sample_sections() -> Vec<Vec<u8>> {
    let mut sections = Vec::new();
    let mut breadcrumb = vec![0u8; 80];
    put_u64(&mut breadcrumb, 8, 0x1001);
    put_u64(&mut breadcrumb, 16, 0x1002);
    put_u64(&mut breadcrumb, 32, 0xdead_0001);
    put_u64(&mut breadcrumb, 40, 0xdead_0002);
    put_u32(&mut breadcrumb, 48, 3);
    put_u64(&mut breadcrumb, 56, 0x2001);
    put_u32(&mut breadcrumb, 64, 2);
    put_u32(&mut breadcrumb, 68, 1);
    put_u64(&mut breadcrumb, 72, 0x2002);
    sections.push(section(b"DRBN", &breadcrumb));

    let mut dred = vec![0u8; 12];
    put_u32(&mut dred, 0, 4);
    put_u32(&mut dred, 4, 7);
    put_u32(&mut dred, 8, 0x887a_0005);
    sections.push(section(b"DRIN", &dred));

    let mut page_fault = vec![0u8; 16];
    put_u64(&mut page_fault, 0, 0x1234_5678_9abc);
    put_u32(&mut page_fault, 8, 3);
    sections.push(section(b"DRPF", &page_fault));

    let mut allocation = vec![0u8; 32];
    put_u64(&mut allocation, 8, 0x1004);
    put_u32(&mut allocation, 16, 34);
    put_u64(&mut allocation, 24, 0xfeed_0001);
    sections.push(section(b"DEAN", &allocation));

    let mut freed = vec![0u8; 32];
    put_u64(&mut freed, 0, 0x1006);
    put_u32(&mut freed, 16, 25);
    put_u64(&mut freed, 24, 0xfeed_0002);
    sections.push(section(b"DFAN", &freed));

    let mut application = vec![0u8; 56];
    put_u64(&mut application, 0, 1);
    put_u64(&mut application, 8, 2);
    put_u64(&mut application, 16, version_number(12, 8, 1, 0));
    put_u64(&mut application, 24, 3);
    put_u64(&mut application, 32, version_number(1, 2, 3, 4));
    application[40..56].copy_from_slice(&[9u8; 16]);
    sections.push(section(b"ApDs", &application));

    let mut caps = vec![0u8; 20];
    put_u32(&mut caps, 0, 1);
    put_u32(&mut caps, 4, 2);
    put_u32(&mut caps, 8, 0x71);
    put_u32(&mut caps, 12, 0x21);
    put_u32(&mut caps, 16, 1);
    sections.push(section(b"DCAC", &caps));

    let mut configuration = vec![0u8; 16];
    put_u32(&mut configuration, 0, 1);
    put_u32(&mut configuration, 4, 2);
    put_u32(&mut configuration, 8, 3);
    put_u32(&mut configuration, 12, 4);
    sections.push(section(b"DvCf", &configuration));

    let mut adapter = vec![0u8; 368];
    put_wide(&mut adapter, 0, "RTX Probe");
    put_u32(&mut adapter, 256, 0x10de);
    put_u32(&mut adapter, 260, 0x2c02);
    put_u32(&mut adapter, 264, 0x1234_5678);
    put_u32(&mut adapter, 268, 0xa1);
    put_u64(&mut adapter, 272, 1024);
    put_u64(&mut adapter, 280, 2048);
    put_u64(&mut adapter, 288, 4096);
    put_u64(&mut adapter, 296, 0x1122_3344_5566_7788);
    put_u32(&mut adapter, 304, 0x20);
    put_u32(&mut adapter, 308, 1);
    put_u32(&mut adapter, 312, 2);
    put_u64(&mut adapter, 320, 0x1234_0001);
    put_u64(&mut adapter, 328, 11);
    put_u64(&mut adapter, 336, 12);
    put_u64(&mut adapter, 344, 13);
    put_u64(&mut adapter, 352, 14);
    put_u32(&mut adapter, 360, 0xc200);
    sections.push(section(b"AdIn", &adapter));

    let mut os = vec![0u8; 48];
    put_u32(&mut os, 0, 10);
    put_u32(&mut os, 4, 0);
    put_u32(&mut os, 8, 26100);
    put_u32(&mut os, 12, 2);
    put_u16(&mut os, 16, 1);
    put_u16(&mut os, 18, 2);
    put_u16(&mut os, 20, 0x100);
    os[22] = 1;
    put_u32(&mut os, 24, 48);
    put_u32(&mut os, 28, 1);
    put_u64(&mut os, 32, 7);
    put_u32(&mut os, 40, 9711);
    sections.push(section(b"OSI1", &os));

    let mut memory_info = vec![0u8; 56];
    put_u64(&mut memory_info, 0, 64);
    put_u64(&mut memory_info, 8, 32);
    put_u64(&mut memory_info, 16, 128);
    put_u64(&mut memory_info, 24, 96);
    put_u64(&mut memory_info, 32, 256);
    put_u64(&mut memory_info, 40, 192);
    put_u32(&mut memory_info, 48, 42);
    put_u16(&mut memory_info, 52, 26);
    put_u16(&mut memory_info, 54, 6000);
    sections.push(section(b"SMI0", &memory_info));

    let mut cpu = vec![0u8; 32 + 40];
    put_u32(&mut cpu, 0, 1);
    put_u32(&mut cpu, 4, 9);
    put_u32(&mut cpu, 8, 16);
    put_u32(&mut cpu, 12, 4096);
    cpu[16] = 1;
    put_u64(&mut cpu, 24, 10_000_000);
    put_u32(&mut cpu, 32, 0);
    put_u32(&mut cpu, 36, 8);
    put_u32(&mut cpu, 40, 16);
    put_u32(&mut cpu, 44, 4500);
    put_u64(&mut cpu, 48, 8);
    put_u64(&mut cpu, 56, 9);
    put_u64(&mut cpu, 64, 10);
    sections.push(section(b"CPI0", &cpu));

    let mut history = Vec::new();
    for operation in [3u32, 4, 5] {
        history.extend_from_slice(&operation.to_le_bytes());
    }
    sections.push(memory(b"DCHR", 0x2001, &history));
    let mut context = vec![0u8; 16];
    put_u32(&mut context, 0, 1);
    put_u64(&mut context, 8, 0x1003);
    sections.push(memory(b"DBCC", 0x2002, &context));

    let mut journal = vec![0u8; 64];
    put_u32(&mut journal, 0, 7);
    put_u32(&mut journal, 4, 42);
    put_u32(&mut journal, 8, 1000);
    put_u64(&mut journal, 16, 0x111);
    put_u64(&mut journal, 24, 0x222);
    put_u64(&mut journal, 32, 0x333);
    put_u64(&mut journal, 40, 0x444);
    put_u64(&mut journal, 48, 0x555);
    put_u64(&mut journal, 56, 11);
    sections.push(memory(b"D3JR", 1, &journal));

    let mut device = vec![0u8; 16];
    put_u32(&mut device, 0, 0xc200);
    put_u64(&mut device, 8, 24);
    sections.push(memory(b"DDv1", 0, &device));

    let mut resource = vec![0u8; 128];
    put_u64(&mut resource, 0, 0x100000);
    put_u64(&mut resource, 8, 12);
    put_u64(&mut resource, 16, 0x200000);
    put_u64(&mut resource, 24, 0x300000);
    put_u64(&mut resource, 32, 0x400000);
    put_u32(&mut resource, 40, 1);
    put_u32(&mut resource, 48, 3);
    put_u64(&mut resource, 64, 256);
    put_u32(&mut resource, 72, 128);
    put_u16(&mut resource, 76, 1);
    put_u16(&mut resource, 78, 1);
    put_u32(&mut resource, 80, 28);
    put_u32(&mut resource, 84, 1);
    put_u32(&mut resource, 88, 0);
    put_u32(&mut resource, 92, 1);
    put_u32(&mut resource, 96, 0x10);
    resource[112..128].copy_from_slice(&[0xab; 16]);
    sections.push(memory(b"DRs0", 1, &resource));

    let mut root_signature = vec![0u8; 40 + 16];
    put_u64(&mut root_signature, 0, 0x500000);
    put_u64(&mut root_signature, 8, 13);
    put_u64(&mut root_signature, 16, 0x600000);
    put_u64(&mut root_signature, 24, 8);
    put_u64(&mut root_signature, 32, 8);
    sections.push(memory(b"DRS0", 1, &root_signature));

    let mut descriptor_heap = vec![0u8; 40];
    put_u64(&mut descriptor_heap, 0, 0x700000);
    put_u64(&mut descriptor_heap, 8, 14);
    put_u64(&mut descriptor_heap, 16, 0x800000);
    put_u32(&mut descriptor_heap, 24, 0);
    put_u32(&mut descriptor_heap, 28, 64);
    put_u32(&mut descriptor_heap, 32, 1);
    put_u32(&mut descriptor_heap, 36, 2);
    sections.push(memory(b"DDH0", 1, &descriptor_heap));

    let mut heap = vec![0u8; 72];
    put_u64(&mut heap, 0, 0x900000);
    put_u64(&mut heap, 8, 15);
    put_u64(&mut heap, 16, 0xa00000);
    put_u64(&mut heap, 24, 4096);
    put_u32(&mut heap, 32, 1);
    put_u32(&mut heap, 36, 0);
    put_u32(&mut heap, 40, 1);
    put_u32(&mut heap, 44, 1);
    put_u32(&mut heap, 48, 2);
    put_u64(&mut heap, 56, 65536);
    put_u32(&mut heap, 64, 0x400);
    sections.push(memory(b"DHp0", 1, &heap));

    let mut fence = vec![0u8; 40];
    put_u64(&mut fence, 0, 0xb00000);
    put_u64(&mut fence, 8, 16);
    put_u64(&mut fence, 16, 0xc00000);
    put_u32(&mut fence, 24, 1);
    put_u64(&mut fence, 32, 99);
    sections.push(memory(b"DFn0", 1, &fence));

    let mut queue = vec![0u8; 40];
    put_u64(&mut queue, 0, 0xd00000);
    put_u64(&mut queue, 8, 17);
    put_u64(&mut queue, 16, 0xe00000);
    put_u32(&mut queue, 24, 0);
    put_u32(&mut queue, 28, -1i32 as u32);
    put_u32(&mut queue, 32, 1);
    put_u32(&mut queue, 36, 3);
    sections.push(memory(b"DCQ0", 1, &queue));

    let mut list = vec![0u8; 32];
    put_u64(&mut list, 0, 0xf00000);
    put_u64(&mut list, 8, 18);
    put_u64(&mut list, 16, 0x1000000);
    put_u32(&mut list, 24, 0);
    put_u32(&mut list, 28, 1);
    sections.push(memory(b"DCL0", 1, &list));

    let mut allocator = vec![0u8; 32];
    put_u64(&mut allocator, 0, 0x1100000);
    put_u64(&mut allocator, 8, 19);
    put_u64(&mut allocator, 16, 0x1200000);
    put_u32(&mut allocator, 24, 2);
    sections.push(memory(b"DCA0", 1, &allocator));

    let mut generic = vec![0u8; 24];
    put_u64(&mut generic, 0, 0x1300000);
    put_u64(&mut generic, 8, 22);
    put_u32(&mut generic, 16, 9);
    sections.push(memory(b"DGO0", 1, &generic));

    let mut legacy = vec![0u8; 48 + 24];
    put_u64(&mut legacy, 0, 0x1400000);
    put_u64(&mut legacy, 8, 20);
    put_u64(&mut legacy, 16, 0x1500000);
    put_u32(&mut legacy, 24, 0);
    put_u32(&mut legacy, 28, 2);
    put_u64(&mut legacy, 32, 8);
    put_u64(&mut legacy, 40, 16);
    sections.push(memory(b"DPS0", 1, &legacy));

    let mut state_object = vec![0u8; 48 + 8];
    put_u64(&mut state_object, 0, 0x1600000);
    put_u64(&mut state_object, 8, 21);
    put_u64(&mut state_object, 16, 0x1700000);
    put_u32(&mut state_object, 24, 3);
    put_u32(&mut state_object, 28, 1);
    put_u64(&mut state_object, 32, 0);
    put_u64(&mut state_object, 40, 8);
    sections.push(memory(b"DSO0", 1, &state_object));

    let mut annotation = vec![0u8; 16];
    put_u64(&mut annotation, 0, 0x99);
    put_u32(&mut annotation, 8, 77);
    annotation[12] = 5;
    sections.push(memory(b"ApAn", 1, &annotation));
    sections.push(memory(b"AADT", 0x99, &[1, 2, 3, 4]));
    let mut map = vec![0u8; 32];
    put_u64(&mut map, 0, 0x123);
    put_u64(&mut map, 8, 2);
    put_u64(&mut map, 16, 0x99);
    put_u64(&mut map, 24, 0x100);
    sections.push(memory(b"AACQ", 0, &map));
    sections.push(memory(b"ApBl", 0x77, &[1, 2, 3]));
    sections.push(memory(b"KmBl", 0, &[]));
    sections.push(memory(b"UmBl", 0, &[4, 4, 4, 4, 4]));
    sections.push(memory(b"UnKn", 9, &[1, 2]));

    for (id, text) in [
        (1u64, "Game.exe"),
        (2, "Game"),
        (3, "Unreal Engine"),
        (7, "Windows 11 Pro"),
        (8, "CPU Name"),
        (9, "GenuineIntel"),
        (10, "Processor"),
        (11, "journal warning"),
        (12, "texture"),
        (13, "root-signature"),
        (14, "desc-heap"),
        (15, "heap-name"),
        (16, "fence-name"),
        (17, "queue-name"),
        (18, "list-name"),
        (19, "allocator-name"),
        (20, "pipeline-name"),
        (21, "state-object-name"),
        (22, "generic-name"),
        (24, "device-name"),
    ] {
        sections.push(memory(b"WSTR", id, &wide(text)));
    }
    for (key, text) in [
        (0x1001u64, "list-wide"),
        (0x1003, "context-wide"),
        (0x1004, "alloc-wide"),
    ] {
        sections.push(memory(b"DRWS", key, &wide(text)));
    }
    sections.push(memory(b"DRAS", 0x1002, &ascii("queue-ascii")));
    sections.push(memory(b"DRAS", 0x1006, &ascii("freed-ascii")));
    sections.push(section(b"UnKn", &[7, 8, 9]));
    sections
}

#[test]
fn dump_parser_reads_header_sections_strings_dred_objects_and_journal() {
    let bytes = assemble(&sample_sections());
    assert!(matches_signature(&bytes));
    let dump = parse(&bytes).expect("dump parses");
    assert_eq!(dump.header.version, 1);
    assert_eq!(
        dump.header.guid.to_string(),
        "00112233-4455-6677-8899-aabbccddeeff"
    );
    assert_eq!(dump.header.device_error_code, 7);
    assert_eq!(dump.header.creation_time, 132_223_296_000_000_000);
    assert!(dump.header.uploaded_to_watson);
    assert_eq!(dump.header.live_debugging_end_status, 1);
    assert_eq!(dump.header.process_id, 4242);
    assert_eq!(dump.header.kernel_mode_device_handle, 0x77);
    assert_eq!(dump.header.wnf_change_stamp, 9);
    assert_eq!(dump.strings.get(&1).map(String::as_str), Some("Game.exe"));
    assert_eq!(dump.sections.len(), sample_sections().len());

    let application = dump.application.expect("application");
    assert_eq!(application.exe_filename.as_deref(), Some("Game.exe"));
    assert_eq!(application.name.as_deref(), Some("Game"));
    assert_eq!(application.version.to_string(), "12.8.1.0");
    assert_eq!(application.engine_name.as_deref(), Some("Unreal Engine"));
    assert_eq!(application.engine_version.to_string(), "1.2.3.4");
    assert_eq!(
        application.app_id.to_string(),
        "09090909-0909-0909-0909-090909090909"
    );

    let caps = dump.caps.expect("caps");
    assert!(caps.supported_by_os);
    assert_eq!(caps.driver_tier, 2);
    assert_eq!(caps.driver_options_mask, 0x71);
    assert_eq!(caps.driver_options, 0x21);
    assert!(caps.supported_by_kmd);

    let configuration = dump.device_configuration.expect("configuration");
    assert_eq!(configuration.flags, 1);
    assert_eq!(configuration.gpu_based_validation_flags, 2);
    assert_eq!(configuration.sdk_version, 3);
    assert_eq!(configuration.num_enabled_experimental_features, 4);

    let adapter = dump.adapter.expect("adapter");
    assert_eq!(adapter.name, "RTX Probe");
    assert_eq!(adapter.vendor_id, 0x10de);
    assert_eq!(adapter.device_id, 0x2c02);
    assert_eq!(adapter.subsys_id, 0x1234_5678);
    assert_eq!(adapter.revision, 0xa1);
    assert_eq!(adapter.dedicated_video_memory, 1024);
    assert_eq!(adapter.dedicated_system_memory, 2048);
    assert_eq!(adapter.shared_system_memory, 4096);
    assert_eq!(adapter.luid, 0x1122_3344_5566_7788);
    assert_eq!(adapter.flags, 0x20);
    assert_eq!(adapter.graphics_preemption, 1);
    assert_eq!(adapter.compute_preemption, 2);
    assert_eq!(adapter.driver_version, 0x1234_0001);
    assert_eq!(adapter.dedicated_used, 11);
    assert_eq!(adapter.dedicated_budget, 12);
    assert_eq!(adapter.system_used, 13);
    assert_eq!(adapter.system_budget, 14);
    assert_eq!(adapter.minimum_feature_level, 0xc200);

    let os = dump.os.expect("os");
    assert_eq!(os.major_version, 10);
    assert_eq!(os.build_number, 26100);
    assert_eq!(os.service_pack_major, 1);
    assert_eq!(os.service_pack_minor, 2);
    assert_eq!(os.suite_mask, 0x100);
    assert_eq!(os.product_type, 1);
    assert_eq!(os.product_edition, 48);
    assert!(os.developer_mode_enabled);
    assert_eq!(os.description.as_deref(), Some("Windows 11 Pro"));
    assert_eq!(os.update_build_revision, Some(9711));

    let memory = dump.system_memory.expect("system memory");
    assert_eq!(memory.total_physical_memory, 64);
    assert_eq!(memory.available_physical_memory, 32);
    assert_eq!(memory.total_page_file, 128);
    assert_eq!(memory.available_page_file, 96);
    assert_eq!(memory.total_virtual_memory, 256);
    assert_eq!(memory.available_virtual_memory, 192);
    assert_eq!(memory.memory_load, 42);
    assert_eq!(memory.memory_type, 26);
    assert_eq!(memory.memory_speed_mts, 6000);

    let cpu = dump.cpu.expect("cpu");
    assert_eq!(cpu.processor_package_count, 1);
    assert_eq!(cpu.processor_architecture, 9);
    assert_eq!(cpu.total_logical_processors, 16);
    assert_eq!(cpu.page_size, 4096);
    assert!(cpu.virtualization_enabled);
    assert_eq!(cpu.timestamp_clock_frequency_hz, 10_000_000);
    assert_eq!(cpu.packages.len(), 1);
    assert_eq!(cpu.packages[0].physical_core_count, 8);
    assert_eq!(cpu.packages[0].logical_core_count, 16);
    assert_eq!(cpu.packages[0].max_clock_mhz, 4500);
    assert_eq!(cpu.packages[0].processor_name.as_deref(), Some("CPU Name"));
    assert_eq!(
        cpu.packages[0].vendor_string.as_deref(),
        Some("GenuineIntel")
    );
    assert_eq!(cpu.packages[0].device_string.as_deref(), Some("Processor"));

    let dred = dump.dred.expect("dred");
    assert_eq!(dred.version, 4);
    assert_eq!(dred.device_state, 7);
    assert_eq!(dred.device_removed_reason, 0x887a_0005_u32 as i32);
    assert_eq!(dump.breadcrumbs.len(), 1);
    let breadcrumb = &dump.breadcrumbs[0];
    assert_eq!(breadcrumb.command_list.as_deref(), Some("list-wide"));
    assert_eq!(breadcrumb.command_queue.as_deref(), Some("queue-ascii"));
    assert_eq!(breadcrumb.graphics_command_list_address, 0xdead_0001);
    assert_eq!(breadcrumb.command_queue_address, 0xdead_0002);
    assert_eq!(breadcrumb.breadcrumb_count, 3);
    assert_eq!(breadcrumb.last_breadcrumb, Some(2));
    assert_eq!(breadcrumb.operations, vec![3, 4, 5]);
    assert_eq!(breadcrumb.contexts.len(), 1);
    assert_eq!(breadcrumb.contexts[0].index, 1);
    assert_eq!(
        breadcrumb.contexts[0].context.as_deref(),
        Some("context-wide")
    );

    let page_fault = dump.page_fault.expect("page fault");
    assert_eq!(page_fault.address, 0x1234_5678_9abc);
    assert_eq!(page_fault.flags, 3);
    assert_eq!(dump.existing_allocations.len(), 1);
    assert_eq!(
        dump.existing_allocations[0].name.as_deref(),
        Some("alloc-wide")
    );
    assert_eq!(dump.existing_allocations[0].allocation_type, 34);
    assert_eq!(dump.existing_allocations[0].object_address, 0xfeed_0001);
    assert_eq!(dump.freed_allocations.len(), 1);
    assert_eq!(
        dump.freed_allocations[0].name.as_deref(),
        Some("freed-ascii")
    );
    assert_eq!(dump.freed_allocations[0].allocation_type, 25);

    assert_eq!(dump.journal.len(), 1);
    let entry = &dump.journal[0];
    assert_eq!(entry.code, 7);
    assert_eq!(entry.thread_id, 42);
    assert_eq!(entry.tick_count, 1000);
    assert_eq!(entry.stack_capture_address, [0x111, 0x222, 0x333]);
    assert_eq!(entry.entry_point_address, 0x444);
    assert_eq!(entry.caller_address, 0x555);
    assert_eq!(entry.message.as_deref(), Some("journal warning"));

    let objects = &dump.objects;
    assert_eq!(objects.devices.len(), 1);
    assert_eq!(objects.devices[0].minimum_feature_level, 0xc200);
    assert_eq!(objects.devices[0].name.as_deref(), Some("device-name"));
    assert_eq!(objects.resources.len(), 1);
    let resource = &objects.resources[0];
    assert_eq!(resource.name.as_deref(), Some("texture"));
    assert_eq!(resource.gpu_virtual_address, 0x300000);
    assert_eq!(resource.heap_type, 1);
    assert_eq!(resource.dimension, 3);
    assert_eq!(resource.width, 256);
    assert_eq!(resource.height, 128);
    assert_eq!(resource.depth_or_array_size, 1);
    assert_eq!(resource.mip_levels, 1);
    assert_eq!(resource.format, 28);
    assert_eq!(resource.layout, 1);
    assert_eq!(resource.flags, 0x10);
    assert_eq!(
        resource.layout_guid.to_string(),
        "abababab-abab-abab-abab-abababababab"
    );
    assert_eq!(objects.root_signatures.len(), 1);
    assert_eq!(
        objects.root_signatures[0].name.as_deref(),
        Some("root-signature")
    );
    assert_eq!(objects.root_signatures[0].offset, 8);
    assert_eq!(objects.root_signatures[0].size, 8);
    assert_eq!(objects.descriptor_heaps.len(), 1);
    assert_eq!(objects.descriptor_heaps[0].num_descriptors, 64);
    assert_eq!(objects.descriptor_heaps[0].flags, 1);
    assert_eq!(objects.descriptor_heaps[0].node_mask, 2);
    assert_eq!(objects.heaps.len(), 1);
    assert_eq!(objects.heaps[0].size_in_bytes, 4096);
    assert_eq!(objects.heaps[0].heap_type, 1);
    assert_eq!(objects.heaps[0].memory_pool, 1);
    assert_eq!(objects.heaps[0].alignment, 65536);
    assert_eq!(objects.heaps[0].flags, 0x400);
    assert_eq!(objects.fences.len(), 1);
    assert_eq!(objects.fences[0].completed_value, 99);
    assert_eq!(objects.command_queues.len(), 1);
    assert_eq!(objects.command_queues[0].priority, -1);
    assert_eq!(objects.command_queues[0].node_mask, 3);
    assert_eq!(objects.command_lists.len(), 1);
    assert_eq!(objects.command_lists[0].node_mask, 1);
    assert_eq!(objects.command_allocators.len(), 1);
    assert_eq!(objects.command_allocators[0].list_type, 2);
    assert_eq!(objects.generics.len(), 1);
    assert_eq!(objects.generics[0].object_type, 9);
    assert_eq!(objects.legacy_pipelines.len(), 1);
    assert_eq!(objects.legacy_pipelines[0].subobject_count, 2);
    assert_eq!(objects.legacy_pipelines[0].subobject_size, 16);
    assert_eq!(objects.state_objects.len(), 1);
    assert_eq!(objects.state_objects[0].object_type, 3);
    assert_eq!(objects.state_objects[0].subobject_size, 8);

    assert_eq!(dump.annotations.len(), 1);
    assert_eq!(dump.annotations[0].id, 0x99);
    assert_eq!(dump.annotations[0].metadata, 77);
    assert_eq!(dump.annotations[0].annotation_type, 5);
    assert_eq!(dump.annotation_data.len(), 1);
    assert_eq!(dump.annotation_data[0].size, 4);
    assert_eq!(dump.annotation_maps.len(), 1);
    assert_eq!(
        dump.annotation_maps[0].kind,
        AnnotationMapKind::CommandQueue
    );
    assert_eq!(dump.annotation_maps[0].annotation_ids, vec![0x99, 0x100]);
    assert_eq!(dump.blobs.len(), 3);
    assert_eq!(dump.blobs[0].kind, BlobKind::Application);
    assert_eq!(dump.blobs[0].size, 3);
    assert_eq!(dump.blobs[1].kind, BlobKind::KernelMode);
    assert_eq!(dump.blobs[2].kind, BlobKind::UserMode);
    assert_eq!(dump.blobs[2].size, 5);
    assert_eq!(dump.unknown_memory.len(), 1);
    assert_eq!(dump.unknown_memory[0].mem_type, FourCc::new(*b"UnKn"));
    assert_eq!(dump.unknown_memory[0].key, 9);
    assert_eq!(dump.unknown_memory[0].size, 2);
}

#[test]
fn dump_parser_rejects_truncated_and_malformed_files() {
    assert!(matches!(parse(&[0u8; 10]), Err(Error::ShortHeader(10))));
    assert!(matches!(
        parse(&[0u8; HEADER_SIZE]),
        Err(Error::InvalidSignature(0))
    ));
    let mut bad_version = base_header();
    put_u32(&mut bad_version, 4, 2);
    assert!(matches!(
        parse(&bad_version),
        Err(Error::UnsupportedVersion(2))
    ));

    let mut truncated_header = base_header();
    truncated_header.extend_from_slice(b"ApDs");
    assert!(matches!(
        parse(&truncated_header),
        Err(Error::TruncatedSectionHeader {
            offset: HEADER_SIZE,
            available: 4
        })
    ));

    let mut truncated_payload = base_header();
    let mut header = Vec::new();
    header.extend_from_slice(b"ApDs");
    header.extend_from_slice(&[0u8; 4]);
    header.extend_from_slice(&56u64.to_le_bytes());
    truncated_payload.extend_from_slice(&header);
    assert!(matches!(
        parse(&truncated_payload),
        Err(Error::TruncatedSectionPayload {
            size: 56,
            available: 0,
            ..
        })
    ));

    let malformed_resource = assemble(&[memory(b"DRs0", 1, &[0u8; 10])]);
    assert!(matches!(
        parse(&malformed_resource),
        Err(Error::InvalidSection { .. })
    ));

    let mut bad_pipeline = vec![0u8; 48 + 8];
    put_u64(&mut bad_pipeline, 32, 4);
    put_u64(&mut bad_pipeline, 40, 8);
    let malformed_pipeline = assemble(&[memory(b"DPS0", 1, &bad_pipeline)]);
    assert!(matches!(
        parse(&malformed_pipeline),
        Err(Error::InvalidSection { .. })
    ));

    let mut missing_history = vec![0u8; 80];
    put_u32(&mut missing_history, 48, 2);
    put_u64(&mut missing_history, 56, 0x7777);
    let malformed_breadcrumb = assemble(&[section(b"DRBN", &missing_history)]);
    assert!(matches!(
        parse(&malformed_breadcrumb),
        Err(Error::InvalidSection { .. })
    ));

    let odd_string = assemble(&[memory(b"WSTR", 1, &[1, 2, 3])]);
    assert!(matches!(
        parse(&odd_string),
        Err(Error::InvalidSection { .. })
    ));
}
