use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use super::{
    AdapterInfo, AllocationNode, Annotation, AnnotationBlob, AnnotationMap, AnnotationMapKind,
    ApplicationDescription, Blob, BlobKind, Breadcrumb, BreadcrumbContext, CapsAndConfig,
    CommandAllocatorSnapshot, CommandListSnapshot, CommandQueueSnapshot, CpuInfo, CpuPackageInfo,
    DescriptorHeapSnapshot, DeviceConfiguration, DeviceSnapshot, DredInfo, DxDump, Error,
    FenceSnapshot, FourCc, GenericObjectSnapshot, Guid, HEADER_SIZE, HEADER_VERSION, Header,
    HeapSnapshot, JournalEntry, MemorySection, ObjectSnapshots, OsInfo, PageFaultInfo,
    PipelineSnapshot, ResourceSnapshot, RootSignatureSnapshot, Section, SystemMemoryInfo, Version,
};

const SIGNATURE: u32 = super::SIGNATURE;

const fn fourcc(bytes: [u8; 4]) -> u32 {
    u32::from_le_bytes(bytes)
}

const SECTION_APP_DESC: u32 = fourcc(*b"ApDs");
const SECTION_DEVICE_CONFIGURATION_DESC: u32 = fourcc(*b"DvCf");
const SECTION_DUMP_CAPS_AND_CONFIG: u32 = fourcc(*b"DCAC");
const SECTION_ADAPTER_INFO: u32 = fourcc(*b"AdIn");
const SECTION_OS_INFO: u32 = fourcc(*b"OSI0");
const SECTION_OS_INFO1: u32 = fourcc(*b"OSI1");
const SECTION_SYSTEM_MEMORY_INFO: u32 = fourcc(*b"SMI0");
const SECTION_CPU_INFO: u32 = fourcc(*b"CPI0");
const SECTION_MEMORY_BUFFER: u32 = fourcc(*b"Memr");
const SECTION_DRED_INFO: u32 = fourcc(*b"DRIN");
const SECTION_DRED_BREADCRUMB_NODE: u32 = fourcc(*b"DRBN");
const SECTION_DRED_PAGE_FAULT_INFO: u32 = fourcc(*b"DRPF");
const SECTION_DRED_EXIST_ALLOC_NODE: u32 = fourcc(*b"DEAN");
const SECTION_DRED_FREED_ALLOC_NODE: u32 = fourcc(*b"DFAN");

const MEM_TYPE_APP_BLOB: u32 = fourcc(*b"ApBl");
const MEM_TYPE_KMD_BLOB: u32 = fourcc(*b"KmBl");
const MEM_TYPE_UMD_BLOB: u32 = fourcc(*b"UmBl");
const MEM_TYPE_DRED_A_STR: u32 = fourcc(*b"DRAS");
const MEM_TYPE_DRED_W_STR: u32 = fourcc(*b"DRWS");
const MEM_TYPE_DRED_CMD_HSTR: u32 = fourcc(*b"DCHR");
const MEM_TYPE_DRED_BRDC_CTX: u32 = fourcc(*b"DBCC");
const MEM_TYPE_D3D_JOURNAL: u32 = fourcc(*b"D3JR");
const MEM_TYPE_D3D_OBJECT_DEVICE: u32 = fourcc(*b"DDv0");
const MEM_TYPE_D3D_OBJECT_DEVICE1: u32 = fourcc(*b"DDv1");
const MEM_TYPE_D3D_OBJECT_RESOURCES: u32 = fourcc(*b"DRs0");
const MEM_TYPE_D3D_OBJECT_ROOT_SIGNATURE_BLOBS: u32 = fourcc(*b"DRS0");
const MEM_TYPE_D3D_OBJECT_DESCRIPTOR_HEAPS: u32 = fourcc(*b"DDH0");
const MEM_TYPE_D3D_OBJECT_HEAPS: u32 = fourcc(*b"DHp0");
const MEM_TYPE_D3D_OBJECT_FENCES: u32 = fourcc(*b"DFn0");
const MEM_TYPE_D3D_OBJECT_COMMAND_QUEUES: u32 = fourcc(*b"DCQ0");
const MEM_TYPE_D3D_OBJECT_COMMAND_LISTS: u32 = fourcc(*b"DCL0");
const MEM_TYPE_D3D_OBJECT_COMMAND_ALLOCATORS: u32 = fourcc(*b"DCA0");
const MEM_TYPE_D3D_OBJECT_GENERICS: u32 = fourcc(*b"DGO0");
const MEM_TYPE_D3D_OBJECT_LEGACY_PIPELINE_STATES: u32 = fourcc(*b"DPS0");
const MEM_TYPE_D3D_OBJECT_STATE_OBJECTS: u32 = fourcc(*b"DSO0");
const MEM_TYPE_APP_ANNOTATIONS: u32 = fourcc(*b"ApAn");
const MEM_TYPE_APP_ANNOTATION_DATA: u32 = fourcc(*b"AADT");
const MEM_TYPE_APP_COMMAND_QUEUE_ANNOTATION_ID_MAP: u32 = fourcc(*b"AACQ");
const MEM_TYPE_APP_COMMAND_ALLOCATOR_ANNOTATION_ID_MAP: u32 = fourcc(*b"AACA");
const MEM_TYPE_W_STR: u32 = fourcc(*b"WSTR");

const INVALID_STRING_ID: u64 = u64::MAX;

#[derive(Clone, Copy)]
struct RawSection<'a> {
    kind: FourCc,
    offset: usize,
    payload: &'a [u8],
}

#[derive(Clone, Copy)]
struct MemoryBlock<'a> {
    section_offset: usize,
    mem_type: FourCc,
    key: u64,
    data: &'a [u8],
}

#[derive(Default)]
struct Decoded {
    application: Option<ApplicationDescription>,
    caps: Option<CapsAndConfig>,
    device_configuration: Option<DeviceConfiguration>,
    adapter: Option<AdapterInfo>,
    os: Option<OsInfo>,
    system_memory: Option<SystemMemoryInfo>,
    cpu: Option<CpuInfo>,
    dred: Option<DredInfo>,
    breadcrumbs: Vec<Breadcrumb>,
    page_fault: Option<PageFaultInfo>,
    existing_allocations: Vec<AllocationNode>,
    freed_allocations: Vec<AllocationNode>,
    journal: Vec<JournalEntry>,
    objects: ObjectSnapshots,
    annotations: Vec<Annotation>,
    annotation_data: Vec<AnnotationBlob>,
    annotation_maps: Vec<AnnotationMap>,
    blobs: Vec<Blob>,
    unknown_memory: Vec<MemorySection>,
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn i32_at(bytes: &[u8], offset: usize) -> i32 {
    u32_at(bytes, offset) as i32
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
        bytes[offset + 4],
        bytes[offset + 5],
        bytes[offset + 6],
        bytes[offset + 7],
    ])
}

fn version_at(value: u64) -> Version {
    Version {
        major: (value >> 48) as u16,
        minor: (value >> 32) as u16,
        build: (value >> 16) as u16,
        revision: value as u16,
    }
}

fn guid_at(bytes: &[u8], offset: usize) -> Guid {
    let mut value = [0u8; 16];
    value.copy_from_slice(&bytes[offset..offset + 16]);
    Guid(value)
}

fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes(*chunk))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

fn decode_ascii(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn invalid_section(section: &RawSection<'_>, reason: impl Into<String>) -> Error {
    Error::InvalidSection {
        kind: section.kind,
        offset: section.offset,
        reason: reason.into(),
    }
}

fn invalid_memory(block: &MemoryBlock<'_>, reason: impl Into<String>) -> Error {
    Error::InvalidSection {
        kind: FourCc(SECTION_MEMORY_BUFFER),
        offset: block.section_offset,
        reason: format!("memory type {}: {}", block.mem_type, reason.into()),
    }
}

fn expect_payload(section: &RawSection<'_>, expected: usize) -> Result<(), Error> {
    if section.payload.len() != expected {
        return Err(invalid_section(
            section,
            format!(
                "payload is {} byte(s), expected {expected}",
                section.payload.len()
            ),
        ));
    }
    Ok(())
}

fn read_memory(section: RawSection<'_>) -> Result<MemoryBlock<'_>, Error> {
    if section.payload.len() < 24 {
        return Err(invalid_section(
            &section,
            format!(
                "memory header needs 24 byte(s), payload has {}",
                section.payload.len()
            ),
        ));
    }
    let payload = section.payload;
    let mem_type = FourCc(u32_at(payload, 0));
    let size = u64_at(payload, 8);
    let key = u64_at(payload, 16);
    let available = payload.len() - 24;
    let size = usize::try_from(size)
        .map_err(|_| invalid_section(&section, "memory section size exceeds host address space"))?;
    if size > available {
        return Err(invalid_section(
            &section,
            format!(
                "memory type {mem_type} declares {size} data byte(s), only {available} available"
            ),
        ));
    }
    Ok(MemoryBlock {
        section_offset: section.offset,
        mem_type,
        key,
        data: &payload[24..24 + size],
    })
}

fn read_sections(data: &[u8]) -> Result<Vec<RawSection<'_>>, Error> {
    let mut sections = Vec::new();
    let mut offset = HEADER_SIZE;
    while offset < data.len() {
        let available = data.len() - offset;
        if available < 16 {
            return Err(Error::TruncatedSectionHeader { offset, available });
        }
        let kind = FourCc(u32_at(data, offset));
        let size = u64_at(data, offset + 8);
        let payload_offset = offset + 16;
        let available = data.len() - payload_offset;
        let size = usize::try_from(size).map_err(|_| Error::InvalidSection {
            kind,
            offset,
            reason: "payload size exceeds host address space".to_owned(),
        })?;
        if size > available {
            return Err(Error::TruncatedSectionPayload {
                kind,
                offset,
                size: size as u64,
                available,
            });
        }
        sections.push(RawSection {
            kind,
            offset,
            payload: &data[payload_offset..payload_offset + size],
        });
        offset = payload_offset + size;
    }
    Ok(sections)
}

pub fn matches_signature(data: &[u8]) -> bool {
    data.len() >= HEADER_SIZE && u32_at(data, 0) == SIGNATURE
}

pub fn is_dump_file(path: &Path) -> Result<bool, Error> {
    let mut file = std::fs::File::open(path)?;
    let mut header = [0u8; 4];
    let read = file.read(&mut header)?;
    Ok(read == header.len() && u32_at(&header, 0) == SIGNATURE)
}

pub fn parse_file(path: &Path) -> Result<DxDump, Error> {
    parse(&std::fs::read(path)?)
}

pub fn parse(data: &[u8]) -> Result<DxDump, Error> {
    if data.len() < HEADER_SIZE {
        return Err(Error::ShortHeader(data.len()));
    }
    let signature = u32_at(data, 0);
    if signature != SIGNATURE {
        return Err(Error::InvalidSignature(signature));
    }
    let version = u32_at(data, 4);
    if version != HEADER_VERSION {
        return Err(Error::UnsupportedVersion(version));
    }
    let header = Header {
        version,
        guid: guid_at(data, 8),
        device_error_code: u32_at(data, 24),
        creation_time: u64_at(data, 28),
        uploaded_to_watson: i32_at(data, 36) != 0,
        live_debugging_end_status: u32_at(data, 40),
        process_id: u32_at(data, 44),
        kernel_mode_device_handle: u32_at(data, 48),
        wnf_change_stamp: u32_at(data, 52),
    };
    let raw_sections = read_sections(data)?;
    let memories: Vec<Option<MemoryBlock<'_>>> = raw_sections
        .iter()
        .map(|section| {
            if section.kind.0 == SECTION_MEMORY_BUFFER {
                read_memory(*section).map(Some)
            } else {
                Ok(None)
            }
        })
        .collect::<Result<_, Error>>()?;
    let mut strings = BTreeMap::new();
    let mut dred_ascii = BTreeMap::new();
    let mut dred_wide = BTreeMap::new();
    let mut histories = BTreeMap::new();
    let mut contexts = BTreeMap::new();
    for block in memories.iter().flatten() {
        match block.mem_type.0 {
            MEM_TYPE_W_STR => {
                if block.data.len() % 2 != 0 {
                    return Err(invalid_memory(block, "UTF-16 string has odd byte length"));
                }
                strings.insert(block.key, decode_utf16(block.data));
            }
            MEM_TYPE_DRED_A_STR => {
                dred_ascii.insert(block.key, decode_ascii(block.data));
            }
            MEM_TYPE_DRED_W_STR => {
                if block.data.len() % 2 != 0 {
                    return Err(invalid_memory(block, "UTF-16 string has odd byte length"));
                }
                dred_wide.insert(block.key, decode_utf16(block.data));
            }
            MEM_TYPE_DRED_CMD_HSTR => {
                if block.data.len() % 4 != 0 {
                    return Err(invalid_memory(
                        block,
                        "breadcrumb history is not a u32 array",
                    ));
                }
                let operations = block
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|chunk| u32_at(chunk, 0))
                    .collect();
                histories.insert(block.key, operations);
            }
            MEM_TYPE_DRED_BRDC_CTX => {
                if block.data.len() % 16 != 0 {
                    return Err(invalid_memory(
                        block,
                        "breadcrumb contexts are not 16-byte records",
                    ));
                }
                let entries = block
                    .data
                    .as_chunks::<16>()
                    .0
                    .iter()
                    .map(|chunk| (u32_at(chunk, 0), u64_at(chunk, 8)))
                    .collect();
                contexts.insert(block.key, entries);
            }
            _ => {}
        }
    }
    let mut decoder = Decoder {
        strings: &strings,
        dred_ascii: &dred_ascii,
        dred_wide: &dred_wide,
        histories: &histories,
        contexts: &contexts,
        output: Decoded::default(),
    };
    for (section, memory) in raw_sections.iter().zip(&memories) {
        decoder.section(section, memory.as_ref())?;
    }
    let sections = raw_sections
        .iter()
        .map(|section| Section {
            kind: section.kind,
            offset: section.offset as u64,
            size: section.payload.len() as u64,
        })
        .collect();
    let output = decoder.output;
    Ok(DxDump {
        header,
        sections,
        strings,
        application: output.application,
        caps: output.caps,
        device_configuration: output.device_configuration,
        adapter: output.adapter,
        os: output.os,
        system_memory: output.system_memory,
        cpu: output.cpu,
        dred: output.dred,
        breadcrumbs: output.breadcrumbs,
        page_fault: output.page_fault,
        existing_allocations: output.existing_allocations,
        freed_allocations: output.freed_allocations,
        journal: output.journal,
        objects: output.objects,
        annotations: output.annotations,
        annotation_data: output.annotation_data,
        annotation_maps: output.annotation_maps,
        blobs: output.blobs,
        unknown_memory: output.unknown_memory,
    })
}
struct Decoder<'a> {
    strings: &'a BTreeMap<u64, String>,
    dred_ascii: &'a BTreeMap<u64, String>,
    dred_wide: &'a BTreeMap<u64, String>,
    histories: &'a BTreeMap<u64, Vec<u32>>,
    contexts: &'a BTreeMap<u64, Vec<(u32, u64)>>,
    output: Decoded,
}

impl Decoder<'_> {
    fn string(&self, id: u64) -> Option<String> {
        if id == INVALID_STRING_ID {
            None
        } else {
            self.strings.get(&id).cloned()
        }
    }

    fn dred_name(&self, ascii: u64, wide: u64) -> Option<String> {
        let wide_text = if wide == 0 {
            None
        } else {
            self.dred_wide
                .get(&wide)
                .filter(|text| !text.is_empty())
                .cloned()
        };
        wide_text.or_else(|| {
            if ascii == 0 {
                None
            } else {
                self.dred_ascii
                    .get(&ascii)
                    .filter(|text| !text.is_empty())
                    .cloned()
            }
        })
    }

    fn dred_context(&self, address: u64) -> Option<String> {
        if address == 0 {
            return None;
        }
        self.dred_wide
            .get(&address)
            .filter(|text| !text.is_empty())
            .cloned()
    }

    fn section(
        &mut self,
        section: &RawSection<'_>,
        memory: Option<&MemoryBlock<'_>>,
    ) -> Result<(), Error> {
        match section.kind.0 {
            SECTION_APP_DESC => self.application(section),
            SECTION_DEVICE_CONFIGURATION_DESC => self.device_configuration(section),
            SECTION_DUMP_CAPS_AND_CONFIG => self.caps(section),
            SECTION_ADAPTER_INFO => self.adapter(section),
            SECTION_OS_INFO => self.os(section, false),
            SECTION_OS_INFO1 => self.os(section, true),
            SECTION_SYSTEM_MEMORY_INFO => self.system_memory(section),
            SECTION_CPU_INFO => self.cpu(section),
            SECTION_DRED_INFO => self.dred(section),
            SECTION_DRED_BREADCRUMB_NODE => self.breadcrumb(section),
            SECTION_DRED_PAGE_FAULT_INFO => self.page_fault(section),
            SECTION_DRED_EXIST_ALLOC_NODE => self.allocation(section, false),
            SECTION_DRED_FREED_ALLOC_NODE => self.allocation(section, true),
            SECTION_MEMORY_BUFFER => {
                let Some(block) = memory else {
                    return Err(invalid_section(section, "memory section has no block"));
                };
                self.memory(block)
            }
            _ => Ok(()),
        }
    }

    fn application(&mut self, section: &RawSection<'_>) -> Result<(), Error> {
        expect_payload(section, 56)?;
        let payload = section.payload;
        self.output.application = Some(ApplicationDescription {
            exe_filename: self.string(u64_at(payload, 0)),
            name: self.string(u64_at(payload, 8)),
            version: version_at(u64_at(payload, 16)),
            engine_name: self.string(u64_at(payload, 24)),
            engine_version: version_at(u64_at(payload, 32)),
            app_id: guid_at(payload, 40),
        });
        Ok(())
    }

    fn device_configuration(&mut self, section: &RawSection<'_>) -> Result<(), Error> {
        expect_payload(section, 16)?;
        let payload = section.payload;
        self.output.device_configuration = Some(DeviceConfiguration {
            flags: u32_at(payload, 0),
            gpu_based_validation_flags: u32_at(payload, 4),
            sdk_version: u32_at(payload, 8),
            num_enabled_experimental_features: u32_at(payload, 12),
        });
        Ok(())
    }

    fn caps(&mut self, section: &RawSection<'_>) -> Result<(), Error> {
        expect_payload(section, 20)?;
        let payload = section.payload;
        self.output.caps = Some(CapsAndConfig {
            supported_by_os: i32_at(payload, 0) != 0,
            driver_tier: u32_at(payload, 4),
            driver_options_mask: u32_at(payload, 8),
            driver_options: u32_at(payload, 12),
            supported_by_kmd: u32_at(payload, 16) & 1 != 0,
        });
        Ok(())
    }

    fn adapter(&mut self, section: &RawSection<'_>) -> Result<(), Error> {
        expect_payload(section, 368)?;
        let payload = section.payload;
        self.output.adapter = Some(AdapterInfo {
            name: decode_utf16(&payload[..256]),
            vendor_id: u32_at(payload, 256),
            device_id: u32_at(payload, 260),
            subsys_id: u32_at(payload, 264),
            revision: u32_at(payload, 268),
            dedicated_video_memory: u64_at(payload, 272),
            dedicated_system_memory: u64_at(payload, 280),
            shared_system_memory: u64_at(payload, 288),
            luid: u64_at(payload, 296),
            flags: u32_at(payload, 304),
            graphics_preemption: u32_at(payload, 308),
            compute_preemption: u32_at(payload, 312),
            driver_version: u64_at(payload, 320),
            dedicated_used: u64_at(payload, 328),
            dedicated_budget: u64_at(payload, 336),
            system_used: u64_at(payload, 344),
            system_budget: u64_at(payload, 352),
            minimum_feature_level: u32_at(payload, 360),
        });
        Ok(())
    }

    fn os(&mut self, section: &RawSection<'_>, extended: bool) -> Result<(), Error> {
        expect_payload(section, if extended { 48 } else { 40 })?;
        let payload = section.payload;
        self.output.os = Some(OsInfo {
            major_version: u32_at(payload, 0),
            minor_version: u32_at(payload, 4),
            build_number: u32_at(payload, 8),
            platform_id: u32_at(payload, 12),
            service_pack_major: u16_at(payload, 16),
            service_pack_minor: u16_at(payload, 18),
            suite_mask: u16_at(payload, 20),
            product_type: payload[22],
            product_edition: u32_at(payload, 24),
            developer_mode_enabled: u32_at(payload, 28) & 1 != 0,
            description: self.string(u64_at(payload, 32)),
            update_build_revision: extended.then(|| u32_at(payload, 40)),
        });
        Ok(())
    }

    fn system_memory(&mut self, section: &RawSection<'_>) -> Result<(), Error> {
        expect_payload(section, 56)?;
        let payload = section.payload;
        self.output.system_memory = Some(SystemMemoryInfo {
            total_physical_memory: u64_at(payload, 0),
            available_physical_memory: u64_at(payload, 8),
            total_page_file: u64_at(payload, 16),
            available_page_file: u64_at(payload, 24),
            total_virtual_memory: u64_at(payload, 32),
            available_virtual_memory: u64_at(payload, 40),
            memory_load: u32_at(payload, 48),
            memory_type: u16_at(payload, 52),
            memory_speed_mts: u16_at(payload, 54),
        });
        Ok(())
    }

    fn cpu(&mut self, section: &RawSection<'_>) -> Result<(), Error> {
        let payload = section.payload;
        if payload.len() < 32 {
            return Err(invalid_section(
                section,
                format!(
                    "CPU section is {} byte(s), expected at least 32",
                    payload.len()
                ),
            ));
        }
        let count = u32_at(payload, 0) as usize;
        let expected = count
            .checked_mul(40)
            .and_then(|bytes| bytes.checked_add(32))
            .ok_or_else(|| invalid_section(section, "CPU package array size overflows"))?;
        if payload.len() != expected {
            return Err(invalid_section(
                section,
                format!(
                    "CPU section declares {count} package(s) ({expected} bytes), payload has {} byte(s)",
                    payload.len()
                ),
            ));
        }
        let mut packages = Vec::with_capacity(count);
        for chunk in payload[32..].as_chunks::<40>().0 {
            packages.push(CpuPackageInfo {
                processor_index: u32_at(chunk, 0),
                physical_core_count: u32_at(chunk, 4),
                logical_core_count: u32_at(chunk, 8),
                max_clock_mhz: u32_at(chunk, 12),
                processor_name: self.string(u64_at(chunk, 16)),
                vendor_string: self.string(u64_at(chunk, 24)),
                device_string: self.string(u64_at(chunk, 32)),
            });
        }
        self.output.cpu = Some(CpuInfo {
            processor_package_count: count as u32,
            processor_architecture: u32_at(payload, 4),
            total_logical_processors: u32_at(payload, 8),
            page_size: u32_at(payload, 12),
            virtualization_enabled: payload[16] != 0,
            timestamp_clock_frequency_hz: u64_at(payload, 24),
            packages,
        });
        Ok(())
    }

    fn dred(&mut self, section: &RawSection<'_>) -> Result<(), Error> {
        expect_payload(section, 12)?;
        let payload = section.payload;
        self.output.dred = Some(DredInfo {
            version: u32_at(payload, 0),
            device_state: u32_at(payload, 4),
            device_removed_reason: i32_at(payload, 8),
        });
        Ok(())
    }

    fn breadcrumb(&mut self, section: &RawSection<'_>) -> Result<(), Error> {
        expect_payload(section, 80)?;
        let payload = section.payload;
        let command_list = self.dred_name(u64_at(payload, 0), u64_at(payload, 8));
        let command_queue = self.dred_name(u64_at(payload, 16), u64_at(payload, 24));
        let graphics_command_list_address = u64_at(payload, 32);
        let command_queue_address = u64_at(payload, 40);
        let breadcrumb_count = u32_at(payload, 48);
        let history_address = u64_at(payload, 56);
        let last_value = u32_at(payload, 64);
        let context_count = u32_at(payload, 68);
        let context_address = u64_at(payload, 72);
        let operations = if breadcrumb_count == 0 || history_address == 0 {
            Vec::new()
        } else {
            let history = self.histories.get(&history_address).ok_or_else(|| {
                invalid_section(
                    section,
                    format!("breadcrumb command history at 0x{history_address:x} is missing"),
                )
            })?;
            let count = breadcrumb_count as usize;
            if history.len() < count {
                return Err(invalid_section(
                    section,
                    format!(
                        "breadcrumb history at 0x{history_address:x} holds {} operation(s), {count} declared",
                        history.len()
                    ),
                ));
            }
            history[..count].to_vec()
        };
        let contexts = if context_count == 0 || context_address == 0 {
            Vec::new()
        } else {
            let entries = self.contexts.get(&context_address).ok_or_else(|| {
                invalid_section(
                    section,
                    format!("breadcrumb contexts at 0x{context_address:x} are missing"),
                )
            })?;
            let count = context_count as usize;
            if entries.len() < count {
                return Err(invalid_section(
                    section,
                    format!(
                        "breadcrumb contexts at 0x{context_address:x} hold {} entry(ies), {count} declared",
                        entries.len()
                    ),
                ));
            }
            entries[..count]
                .iter()
                .map(|&(index, address)| BreadcrumbContext {
                    index,
                    context: self.dred_context(address),
                })
                .collect()
        };
        self.output.breadcrumbs.push(Breadcrumb {
            command_list,
            command_queue,
            graphics_command_list_address,
            command_queue_address,
            breadcrumb_count,
            last_breadcrumb: (last_value != u32::MAX).then_some(last_value),
            operations,
            contexts,
        });
        Ok(())
    }

    fn page_fault(&mut self, section: &RawSection<'_>) -> Result<(), Error> {
        expect_payload(section, 16)?;
        let payload = section.payload;
        self.output.page_fault = Some(PageFaultInfo {
            address: u64_at(payload, 0),
            flags: u32_at(payload, 8),
        });
        Ok(())
    }

    fn allocation(&mut self, section: &RawSection<'_>, freed: bool) -> Result<(), Error> {
        expect_payload(section, 32)?;
        let payload = section.payload;
        let name = self.dred_name(u64_at(payload, 0), u64_at(payload, 8));
        let node = AllocationNode {
            name,
            allocation_type: i32_at(payload, 16),
            object_address: u64_at(payload, 24),
        };
        if freed {
            self.output.freed_allocations.push(node);
        } else {
            self.output.existing_allocations.push(node);
        }
        Ok(())
    }
}
fn element_count(block: &MemoryBlock<'_>) -> Result<usize, Error> {
    usize::try_from(block.key).map_err(|_| {
        invalid_memory(
            block,
            format!("element count {} exceeds host address space", block.key),
        )
    })
}

fn array<'a>(
    block: &MemoryBlock<'a>,
    count: usize,
    stride: usize,
    label: &str,
) -> Result<&'a [u8], Error> {
    let expected = count
        .checked_mul(stride)
        .ok_or_else(|| invalid_memory(block, format!("{label} array size overflows")))?;
    if block.data.len() != expected {
        return Err(invalid_memory(
            block,
            format!(
                "{label} array declares {count} element(s) of {stride} byte(s) ({expected} bytes), payload has {} byte(s)",
                block.data.len()
            ),
        ));
    }
    Ok(block.data)
}

fn index_table<'a>(
    block: &MemoryBlock<'a>,
    count: usize,
    stride: usize,
    label: &str,
) -> Result<(&'a [u8], &'a [u8]), Error> {
    let table = count
        .checked_mul(stride)
        .ok_or_else(|| invalid_memory(block, format!("{label} table size overflows")))?;
    if block.data.len() < table {
        return Err(invalid_memory(
            block,
            format!(
                "{label} table declares {count} element(s) of {stride} byte(s) ({table} bytes), payload has {} byte(s)",
                block.data.len()
            ),
        ));
    }
    Ok((&block.data[..table], &block.data[table..]))
}

fn blob_slice<'a>(
    blob: &'a [u8],
    offset: u64,
    size: u64,
    block: &MemoryBlock<'_>,
    label: &str,
) -> Result<&'a [u8], Error> {
    let offset = usize::try_from(offset)
        .map_err(|_| invalid_memory(block, format!("{label} offset exceeds host address space")))?;
    let size = usize::try_from(size)
        .map_err(|_| invalid_memory(block, format!("{label} size exceeds host address space")))?;
    let end = offset.checked_add(size).filter(|end| *end <= blob.len());
    let Some(end) = end else {
        return Err(invalid_memory(
            block,
            format!(
                "{label} range offset {offset} size {size} lies outside {} blob byte(s)",
                blob.len()
            ),
        ));
    };
    Ok(&blob[offset..end])
}

impl Decoder<'_> {
    fn memory(&mut self, block: &MemoryBlock<'_>) -> Result<(), Error> {
        match block.mem_type.0 {
            MEM_TYPE_W_STR
            | MEM_TYPE_DRED_A_STR
            | MEM_TYPE_DRED_W_STR
            | MEM_TYPE_DRED_CMD_HSTR
            | MEM_TYPE_DRED_BRDC_CTX => Ok(()),
            MEM_TYPE_APP_BLOB | MEM_TYPE_KMD_BLOB | MEM_TYPE_UMD_BLOB => {
                let kind = match block.mem_type.0 {
                    MEM_TYPE_APP_BLOB => BlobKind::Application,
                    MEM_TYPE_KMD_BLOB => BlobKind::KernelMode,
                    _ => BlobKind::UserMode,
                };
                self.output.blobs.push(Blob {
                    kind,
                    key: block.key,
                    size: block.data.len() as u64,
                });
                Ok(())
            }
            MEM_TYPE_APP_ANNOTATION_DATA => {
                self.output.annotation_data.push(AnnotationBlob {
                    id: block.key,
                    size: block.data.len() as u64,
                });
                Ok(())
            }
            MEM_TYPE_APP_ANNOTATIONS => {
                let count = element_count(block)?;
                let data = array(block, count, 16, "annotation")?;
                for chunk in data.as_chunks::<16>().0 {
                    self.output.annotations.push(Annotation {
                        id: u64_at(chunk, 0),
                        metadata: u32_at(chunk, 8),
                        annotation_type: chunk[12],
                    });
                }
                Ok(())
            }
            MEM_TYPE_APP_COMMAND_QUEUE_ANNOTATION_ID_MAP
            | MEM_TYPE_APP_COMMAND_ALLOCATOR_ANNOTATION_ID_MAP => {
                let kind = if block.mem_type.0 == MEM_TYPE_APP_COMMAND_QUEUE_ANNOTATION_ID_MAP {
                    AnnotationMapKind::CommandQueue
                } else {
                    AnnotationMapKind::CommandAllocator
                };
                if block.data.len() < 16 {
                    return Err(invalid_memory(
                        block,
                        format!(
                            "annotation map needs 16 header byte(s), payload has {}",
                            block.data.len()
                        ),
                    ));
                }
                let ddi_handle = u64_at(block.data, 0);
                let count = usize::try_from(u64_at(block.data, 8)).map_err(|_| {
                    invalid_memory(block, "annotation id count exceeds host address space")
                })?;
                let expected = count
                    .checked_mul(8)
                    .and_then(|bytes| bytes.checked_add(16))
                    .ok_or_else(|| invalid_memory(block, "annotation id array size overflows"))?;
                if block.data.len() != expected {
                    return Err(invalid_memory(
                        block,
                        format!(
                            "annotation map declares {count} id(s) ({expected} bytes), payload has {} byte(s)",
                            block.data.len()
                        ),
                    ));
                }
                let annotation_ids = block.data[16..]
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|chunk| u64_at(chunk, 0))
                    .collect();
                self.output.annotation_maps.push(AnnotationMap {
                    kind,
                    ddi_handle,
                    annotation_ids,
                });
                Ok(())
            }
            MEM_TYPE_D3D_JOURNAL => {
                let count = element_count(block)?;
                let data = array(block, count, 64, "journal")?;
                let mut entries = Vec::with_capacity(count);
                for chunk in data.as_chunks::<64>().0 {
                    let message_id = u64_at(chunk, 56);
                    let message = if message_id == INVALID_STRING_ID {
                        None
                    } else {
                        Some(self.strings.get(&message_id).cloned().ok_or_else(|| {
                            invalid_memory(
                                block,
                                format!("journal message string {message_id} is missing"),
                            )
                        })?)
                    };
                    entries.push(JournalEntry {
                        code: u32_at(chunk, 0),
                        thread_id: u32_at(chunk, 4),
                        tick_count: u32_at(chunk, 8),
                        stack_capture_address: [
                            u64_at(chunk, 16),
                            u64_at(chunk, 24),
                            u64_at(chunk, 32),
                        ],
                        entry_point_address: u64_at(chunk, 40),
                        caller_address: u64_at(chunk, 48),
                        message,
                    });
                }
                self.output.journal.extend(entries);
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_DEVICE => {
                if block.data.len() != 4 {
                    return Err(invalid_memory(
                        block,
                        format!("device object is {} byte(s), expected 4", block.data.len()),
                    ));
                }
                self.output.objects.devices.push(DeviceSnapshot {
                    minimum_feature_level: u32_at(block.data, 0),
                    name: None,
                });
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_DEVICE1 => {
                if block.data.len() != 16 {
                    return Err(invalid_memory(
                        block,
                        format!("device object is {} byte(s), expected 16", block.data.len()),
                    ));
                }
                let name = self.string(u64_at(block.data, 8));
                self.output.objects.devices.push(DeviceSnapshot {
                    minimum_feature_level: u32_at(block.data, 0),
                    name,
                });
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_RESOURCES => {
                let count = element_count(block)?;
                let data = array(block, count, 128, "resource")?;
                for chunk in data.as_chunks::<128>().0 {
                    let name = self.string(u64_at(chunk, 8));
                    self.output.objects.resources.push(ResourceSnapshot {
                        address: u64_at(chunk, 0),
                        name,
                        ddi_handle: u64_at(chunk, 16),
                        gpu_virtual_address: u64_at(chunk, 24),
                        heap_address: u64_at(chunk, 32),
                        heap_type: u32_at(chunk, 40),
                        dimension: u32_at(chunk, 48),
                        width: u64_at(chunk, 64),
                        height: u32_at(chunk, 72),
                        depth_or_array_size: u16_at(chunk, 76),
                        mip_levels: u16_at(chunk, 78),
                        format: u32_at(chunk, 80),
                        sample_count: u32_at(chunk, 84),
                        sample_quality: u32_at(chunk, 88),
                        layout: u32_at(chunk, 92),
                        flags: u32_at(chunk, 96),
                        layout_guid: guid_at(chunk, 112),
                    });
                }
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_ROOT_SIGNATURE_BLOBS => {
                let count = element_count(block)?;
                let (table, blob) = index_table(block, count, 40, "root signature")?;
                for chunk in table.as_chunks::<40>().0 {
                    let offset = u64_at(chunk, 24);
                    let size = u64_at(chunk, 32);
                    blob_slice(blob, offset, size, block, "root signature")?;
                    let name = self.string(u64_at(chunk, 8));
                    self.output
                        .objects
                        .root_signatures
                        .push(RootSignatureSnapshot {
                            address: u64_at(chunk, 0),
                            name,
                            ddi_handle: u64_at(chunk, 16),
                            offset,
                            size,
                        });
                }
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_DESCRIPTOR_HEAPS => {
                let count = element_count(block)?;
                let data = array(block, count, 40, "descriptor heap")?;
                for chunk in data.as_chunks::<40>().0 {
                    let name = self.string(u64_at(chunk, 8));
                    self.output
                        .objects
                        .descriptor_heaps
                        .push(DescriptorHeapSnapshot {
                            address: u64_at(chunk, 0),
                            name,
                            ddi_handle: u64_at(chunk, 16),
                            heap_type: u32_at(chunk, 24),
                            num_descriptors: u32_at(chunk, 28),
                            flags: u32_at(chunk, 32),
                            node_mask: u32_at(chunk, 36),
                        });
                }
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_HEAPS => {
                let count = element_count(block)?;
                let data = array(block, count, 72, "heap")?;
                for chunk in data.as_chunks::<72>().0 {
                    let name = self.string(u64_at(chunk, 8));
                    self.output.objects.heaps.push(HeapSnapshot {
                        address: u64_at(chunk, 0),
                        name,
                        ddi_handle: u64_at(chunk, 16),
                        size_in_bytes: u64_at(chunk, 24),
                        heap_type: u32_at(chunk, 32),
                        cpu_page_property: u32_at(chunk, 36),
                        memory_pool: u32_at(chunk, 40),
                        creation_node_mask: u32_at(chunk, 44),
                        visible_node_mask: u32_at(chunk, 48),
                        alignment: u64_at(chunk, 56),
                        flags: u32_at(chunk, 64),
                    });
                }
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_FENCES => {
                let count = element_count(block)?;
                let data = array(block, count, 40, "fence")?;
                for chunk in data.as_chunks::<40>().0 {
                    let name = self.string(u64_at(chunk, 8));
                    self.output.objects.fences.push(FenceSnapshot {
                        address: u64_at(chunk, 0),
                        name,
                        ddi_handle: u64_at(chunk, 16),
                        flags: u32_at(chunk, 24),
                        completed_value: u64_at(chunk, 32),
                    });
                }
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_COMMAND_QUEUES => {
                let count = element_count(block)?;
                let data = array(block, count, 40, "command queue")?;
                for chunk in data.as_chunks::<40>().0 {
                    let name = self.string(u64_at(chunk, 8));
                    self.output
                        .objects
                        .command_queues
                        .push(CommandQueueSnapshot {
                            address: u64_at(chunk, 0),
                            name,
                            ddi_handle: u64_at(chunk, 16),
                            queue_type: u32_at(chunk, 24),
                            priority: i32_at(chunk, 28),
                            flags: u32_at(chunk, 32),
                            node_mask: u32_at(chunk, 36),
                        });
                }
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_COMMAND_LISTS => {
                let count = element_count(block)?;
                let data = array(block, count, 32, "command list")?;
                for chunk in data.as_chunks::<32>().0 {
                    let name = self.string(u64_at(chunk, 8));
                    self.output.objects.command_lists.push(CommandListSnapshot {
                        address: u64_at(chunk, 0),
                        name,
                        ddi_handle: u64_at(chunk, 16),
                        list_type: u32_at(chunk, 24),
                        node_mask: u32_at(chunk, 28),
                    });
                }
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_COMMAND_ALLOCATORS => {
                let count = element_count(block)?;
                let data = array(block, count, 32, "command allocator")?;
                for chunk in data.as_chunks::<32>().0 {
                    let name = self.string(u64_at(chunk, 8));
                    self.output
                        .objects
                        .command_allocators
                        .push(CommandAllocatorSnapshot {
                            address: u64_at(chunk, 0),
                            name,
                            ddi_handle: u64_at(chunk, 16),
                            list_type: u32_at(chunk, 24),
                        });
                }
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_GENERICS => {
                let count = element_count(block)?;
                let data = array(block, count, 24, "generic object")?;
                for chunk in data.as_chunks::<24>().0 {
                    let name = self.string(u64_at(chunk, 8));
                    self.output.objects.generics.push(GenericObjectSnapshot {
                        address: u64_at(chunk, 0),
                        name,
                        object_type: u32_at(chunk, 16),
                    });
                }
                Ok(())
            }
            MEM_TYPE_D3D_OBJECT_LEGACY_PIPELINE_STATES | MEM_TYPE_D3D_OBJECT_STATE_OBJECTS => {
                let state_objects = block.mem_type.0 == MEM_TYPE_D3D_OBJECT_STATE_OBJECTS;
                let count = element_count(block)?;
                let (table, blob) = index_table(block, count, 48, "pipeline")?;
                for chunk in table.as_chunks::<48>().0 {
                    let subobject_offset = u64_at(chunk, 32);
                    let subobject_size = u64_at(chunk, 40);
                    blob_slice(blob, subobject_offset, subobject_size, block, "pipeline")?;
                    let name = self.string(u64_at(chunk, 8));
                    let snapshot = PipelineSnapshot {
                        address: u64_at(chunk, 0),
                        name,
                        ddi_handle: u64_at(chunk, 16),
                        object_type: u32_at(chunk, 24),
                        subobject_count: u32_at(chunk, 28),
                        subobject_offset,
                        subobject_size,
                    };
                    if state_objects {
                        self.output.objects.state_objects.push(snapshot);
                    } else {
                        self.output.objects.legacy_pipelines.push(snapshot);
                    }
                }
                Ok(())
            }
            _ => {
                self.output.unknown_memory.push(MemorySection {
                    mem_type: block.mem_type,
                    key: block.key,
                    size: block.data.len() as u64,
                });
                Ok(())
            }
        }
    }
}
