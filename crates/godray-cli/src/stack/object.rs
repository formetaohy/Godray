use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use addr2line::LookupResult;
use gimli::{AbbreviationsCacheStrategy, Dwarf, EndianSlice, RunTimeEndian};
use object::read::macho::FatArch;
use object::{BinaryFormat, FileKind, Object, ObjectSection, ObjectSegment};

use super::SymbolInfo;
use crate::Error;

const DWARF_SECTIONS: [&str; 19] = [
    ".debug_abbrev",
    ".debug_addr",
    ".debug_aranges",
    ".debug_info",
    ".debug_line",
    ".debug_line_str",
    ".debug_loc",
    ".debug_loclists",
    ".debug_macinfo",
    ".debug_macro",
    ".debug_names",
    ".debug_ranges",
    ".debug_rnglists",
    ".debug_str",
    ".debug_str_offsets",
    ".debug_types",
    ".debug_frame",
    ".eh_frame",
    ".eh_frame_hdr",
];

#[derive(Default)]
pub(super) struct ObjectIndex {
    files: BTreeMap<String, Vec<PathBuf>>,
}

impl ObjectIndex {
    pub(super) fn insert(&mut self, path: &Path) -> std::io::Result<()> {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return Ok(());
        };
        if !has_object_magic(path)? {
            return Ok(());
        }
        let key = name.to_ascii_lowercase();
        let entries = self.files.entry(key).or_default();
        if !entries.contains(&path.to_path_buf()) {
            entries.push(path.to_path_buf());
        }
        Ok(())
    }

    pub(super) fn find(&self, module: &str) -> Vec<PathBuf> {
        let key = module.to_ascii_lowercase();
        let mut paths = Vec::new();
        for candidate in [key.clone(), format!("{key}.debug"), format!("{key}.dbg")] {
            if let Some(entries) = self.files.get(&candidate) {
                for path in entries {
                    if !paths.contains(path) {
                        paths.push(path.clone());
                    }
                }
            }
        }
        paths
    }
}

fn has_object_magic(path: &Path) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let mut head = [0u8; 4];
    let count = file.read(&mut head)?;
    Ok(matches!(
        &head[..count],
        [0x7f, b'E', b'L', b'F']
            | [0xfe, 0xed, 0xfa, 0xce]
            | [0xce, 0xfa, 0xed, 0xfe]
            | [0xfe, 0xed, 0xfa, 0xcf]
            | [0xcf, 0xfa, 0xed, 0xfe]
            | [0xca, 0xfe, 0xba, 0xbe]
            | [0xca, 0xfe, 0xba, 0xbf]
    ))
}

fn images(data: &[u8]) -> Result<Vec<&[u8]>, object::Error> {
    match FileKind::parse(data)? {
        FileKind::MachOFat32 => {
            let fat = object::read::macho::MachOFatFile32::parse(data)?;
            let mut slices = Vec::with_capacity(fat.arches().len());
            for arch in fat.arches() {
                slices.push(arch.data(data)?);
            }
            Ok(slices)
        }
        FileKind::MachOFat64 => {
            let fat = object::read::macho::MachOFatFile64::parse(data)?;
            let mut slices = Vec::with_capacity(fat.arches().len());
            for arch in fat.arches() {
                slices.push(arch.data(data)?);
            }
            Ok(slices)
        }
        _ => Ok(vec![data]),
    }
}

fn macho_image_base(file: &object::File<'_>) -> Option<u64> {
    if file.format() != BinaryFormat::MachO {
        return None;
    }
    let mut base: Option<u64> = None;
    for segment in file.segments() {
        let name = segment.name().ok().flatten().unwrap_or_default();
        if name == "__PAGEZERO" || name == "__DWARF" || segment.size() == 0 {
            continue;
        }
        let address = segment.address();
        base = Some(base.map_or(address, |current| current.min(address)));
    }
    base
}

fn file_error(path: &Path, error: impl ToString) -> Error {
    Error::StackSymbol {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

fn load_sections<'data>(
    path: &Path,
    file: &object::File<'data>,
) -> Result<BTreeMap<&'static str, Cow<'data, [u8]>>, Error> {
    let mut sections = BTreeMap::new();
    for name in DWARF_SECTIONS {
        let Some(section) = file.section_by_name(name) else {
            continue;
        };
        let data = section
            .uncompressed_data()
            .map_err(|error| file_error(path, error))?;
        sections.insert(name, data);
    }
    Ok(sections)
}

fn lookup_address(
    context: &addr2line::Context<EndianSlice<'_, RunTimeEndian>>,
    symbols: &object::SymbolMap<object::SymbolMapName<'_>>,
    format: BinaryFormat,
    address: u64,
) -> (Option<String>, Option<(String, u32)>) {
    let mut function = None;
    let mut source = None;
    if let LookupResult::Output(Ok(mut frames)) = context.find_frames(address) {
        while let Ok(Some(frame)) = frames.next() {
            if function.is_none()
                && let Some(name) = frame.function
            {
                function = name
                    .demangle()
                    .ok()
                    .map(Cow::into_owned)
                    .or_else(|| name.raw_name().ok().map(Cow::into_owned));
            }
            if source.is_none()
                && let Some(location) = frame.location
                && let (Some(file), Some(line)) = (location.file, location.line)
                && line > 0
            {
                source = Some((file.to_owned(), line));
            }
            if function.is_some() && source.is_some() {
                break;
            }
        }
    }
    if source.is_none()
        && let Ok(Some(location)) = context.find_location(address)
        && let (Some(file), Some(line)) = (location.file, location.line)
        && line > 0
    {
        source = Some((file.to_owned(), line));
    }
    if function.is_none()
        && let Some(symbol) = symbols.containing(address)
    {
        let raw = symbol.name();
        let raw = if format == BinaryFormat::MachO {
            raw.strip_prefix('_').unwrap_or(raw)
        } else {
            raw
        };
        if !raw.is_empty() {
            function = Some(addr2line::demangle_auto(Cow::Borrowed(raw), None).into_owned());
        }
    }
    (function, source)
}

fn resolve_image(
    path: &Path,
    data: &[u8],
    targets: &[u64],
    macho_base: Option<u64>,
    found: &mut BTreeMap<u64, SymbolInfo>,
) -> Result<(), Error> {
    let file = object::File::parse(data).map_err(|error| file_error(path, error))?;
    let format = file.format();
    if format != BinaryFormat::Elf && format != BinaryFormat::MachO {
        return Ok(());
    }
    let sections = load_sections(path, &file)?;
    let endian = if file.is_little_endian() {
        RunTimeEndian::Little
    } else {
        RunTimeEndian::Big
    };
    let mut dwarf = Dwarf::load(|id| {
        let data: &[u8] = sections
            .get(id.name())
            .map(|section| section.as_ref())
            .unwrap_or(&[]);
        Ok::<_, gimli::Error>(EndianSlice::new(data, endian))
    })
    .map_err(|error| file_error(path, error))?;
    dwarf.populate_abbreviations_cache(AbbreviationsCacheStrategy::Duplicates);
    let context = addr2line::Context::from_dwarf(dwarf).map_err(|error| file_error(path, error))?;
    let symbols = file.symbol_map();
    let bias = if format == BinaryFormat::MachO {
        macho_base.unwrap_or(0)
    } else {
        0
    };
    for &offset in targets {
        let mut addresses = Vec::with_capacity(2);
        addresses.push(offset.wrapping_add(bias));
        if bias != 0 {
            addresses.push(offset);
        }
        for address in addresses {
            let (function, source) = lookup_address(&context, &symbols, format, address);
            if function.is_some() || source.is_some() {
                let entry = found.entry(offset).or_default();
                if entry.function.is_none() {
                    entry.function = function;
                }
                if entry.source.is_none() {
                    entry.source = source;
                }
                break;
            }
        }
    }
    Ok(())
}

pub(super) fn resolve(
    paths: &[PathBuf],
    targets: &[u64],
) -> Result<BTreeMap<u64, SymbolInfo>, Error> {
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let data = std::fs::read(path).map_err(|error| file_error(path, error))?;
        files.push((path.clone(), data));
    }
    let mut macho_base: Option<u64> = None;
    for (path, data) in &files {
        let slices = images(data).map_err(|error| file_error(path, error))?;
        for slice in slices {
            let file = object::File::parse(slice).map_err(|error| file_error(path, error))?;
            if let Some(base) = macho_image_base(&file) {
                macho_base = Some(macho_base.map_or(base, |current| current.max(base)));
            }
        }
    }
    let mut found = BTreeMap::new();
    for (path, data) in &files {
        let slices = images(data).map_err(|error| file_error(path, error))?;
        for slice in slices {
            resolve_image(path, slice, targets, macho_base, &mut found)?;
        }
    }
    Ok(found)
}
