use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use godray_core::GraphicsApi;
use godray_format::{Category, RawFile, SectionKind, Verification};
use godray_model::direct3d as d12;
use godray_model::direct3d11 as d11;

const MAX_DEBUG_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_TOTAL_DEBUG_BYTES: usize = 256 * 1024 * 1024;

fn push_unique(roots: &mut Vec<PathBuf>, path: Option<PathBuf>) {
    let Some(path) = path else {
        return;
    };
    if path.as_os_str().is_empty() {
        return;
    }
    if !roots.contains(&path) {
        roots.push(path);
    }
}

pub fn capture_search_roots(output: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    push_unique(&mut roots, output.parent().map(Path::to_path_buf));
    push_unique(&mut roots, std::env::current_dir().ok());
    push_unique(
        &mut roots,
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf)),
    );
    roots
}

fn push_debug_path(bytecode: &[u8], paths: &mut BTreeSet<String>) {
    if let Some(path) = godray_shader::direct3d::debug_path(bytecode) {
        paths.insert(path);
    }
}

pub fn shader_lines(
    capture_path: &Path,
    debug_files: &BTreeMap<String, Vec<u8>>,
    bytecode: &[u8],
) -> Option<godray_shader::dxbc::spdb::LineTable> {
    let files: Vec<(&str, &[u8])> = debug_files
        .iter()
        .map(|(path, data)| (path.as_str(), data.as_slice()))
        .collect();
    let roots: Vec<PathBuf> = capture_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .into_iter()
        .collect();
    godray_shader::direct3d::debug_line_table(bytecode, &files, &roots)
}

pub fn shader_debug_info(
    capture_path: &Path,
    debug_files: &BTreeMap<String, Vec<u8>>,
    bytecode: &[u8],
) -> Option<godray_shader::debug::ShaderDebugInfo> {
    shader_lines(capture_path, debug_files, bytecode).map(|lines| lines.debug_info())
}

fn pipeline_paths(pipeline: &d12::PipelineDesc, paths: &mut BTreeSet<String>) {
    match pipeline {
        d12::PipelineDesc::Graphics(graphics) => {
            for code in [
                graphics.vs.as_slice(),
                graphics.ps.as_slice(),
                graphics.ds.as_slice(),
                graphics.hs.as_slice(),
                graphics.gs.as_slice(),
            ] {
                push_debug_path(code, paths);
            }
        }
        d12::PipelineDesc::Compute(compute) => push_debug_path(&compute.cs, paths),
        d12::PipelineDesc::Stream(stream) => {
            for subobject in &stream.subobjects {
                if let d12::PipelineSubobject::VertexShader(code)
                | d12::PipelineSubobject::PixelShader(code)
                | d12::PipelineSubobject::DomainShader(code)
                | d12::PipelineSubobject::HullShader(code)
                | d12::PipelineSubobject::GeometryShader(code)
                | d12::PipelineSubobject::ComputeShader(code)
                | d12::PipelineSubobject::AmplificationShader(code)
                | d12::PipelineSubobject::MeshShader(code) = subobject
                {
                    push_debug_path(code, paths);
                }
            }
        }
    }
}

fn d3d12_paths(records: &[d12::Record]) -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    for record in records {
        match record {
            d12::Record::Pipeline { pipeline, .. } => pipeline_paths(pipeline, &mut paths),
            d12::Record::StateObject { state_object, .. } => {
                for subobject in &state_object.desc.subobjects {
                    if let d12::StateSubobject::DxilLibrary { library, .. } = subobject {
                        push_debug_path(library, &mut paths);
                    }
                }
            }
            _ => {}
        }
    }
    paths
}

fn d3d11_paths(records: &[d11::Record]) -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    for record in records {
        if let d11::Record::Shader { shader, .. } = record {
            push_debug_path(&shader.bytecode, &mut paths);
        }
    }
    paths
}

fn collect_files(paths: &BTreeSet<String>, roots: &[PathBuf]) -> Vec<d12::DebugFile> {
    let mut files = Vec::new();
    let mut total = 0usize;
    for declared in paths {
        let Some(path) = godray_shader::direct3d::find_debug_file(declared, roots) else {
            continue;
        };
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_DEBUG_FILE_BYTES {
            continue;
        }
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        if total.saturating_add(data.len()) > MAX_TOTAL_DEBUG_BYTES {
            continue;
        }
        total += data.len();
        files.push(d12::DebugFile {
            path: declared.clone(),
            data,
        });
    }
    files
}

pub fn collect_d3d12(records: &mut Vec<d12::Record>, roots: &[PathBuf]) {
    let paths = d3d12_paths(records);
    if paths.is_empty() {
        return;
    }
    let files = collect_files(&paths, roots);
    records.extend(files.into_iter().map(d12::Record::DebugFile));
}

pub fn collect_d3d11(records: &mut Vec<d11::Record>, roots: &[PathBuf]) {
    let paths = d3d11_paths(records);
    if paths.is_empty() {
        return;
    }
    let files = collect_files(&paths, roots);
    records.extend(files.into_iter().map(d11::Record::DebugFile));
}

fn append_files(
    path: &Path,
    existing: &BTreeMap<String, Vec<u8>>,
    files: &[d12::DebugFile],
) -> Result<(), crate::file::Error> {
    let files: Vec<&d12::DebugFile> = files
        .iter()
        .filter(|file| !existing.contains_key(&file.path))
        .collect();
    if files.is_empty() {
        return Ok(());
    }
    let encoded: Vec<(godray_format::ChunkId, Category, Vec<u8>)> = files
        .iter()
        .map(|file| {
            let record = d12::Record::DebugFile((*file).clone());
            Ok((record.chunk_id(), record.category(), record.encode()?))
        })
        .collect::<Result<_, godray_model::Error>>()?;
    let records: Vec<_> = encoded
        .iter()
        .map(|(id, category, payload)| (*id, *category, payload.as_slice()))
        .collect();
    godray_format::append_records(path, SectionKind::Objects, &records)?;
    Ok(())
}

pub fn embed_in_capture(path: &Path, extra_roots: &[PathBuf]) -> Result<(), crate::file::Error> {
    let api = RawFile::open(path)?.api;
    let mut roots = extra_roots.to_vec();
    push_unique(&mut roots, path.parent().map(Path::to_path_buf));
    match api {
        GraphicsApi::Direct3D12 => {
            let capture = crate::file::Capture::load(path, Verification::Structural)?;
            let files = {
                let records: Vec<d12::Record> = capture
                    .pipelines
                    .iter()
                    .map(|(id, pipeline)| d12::Record::Pipeline {
                        id: *id,
                        pipeline: pipeline.clone(),
                    })
                    .chain(capture.state_objects.iter().map(|(id, state_object)| {
                        d12::Record::StateObject {
                            id: *id,
                            state_object: state_object.clone(),
                        }
                    }))
                    .collect();
                let paths = d3d12_paths(&records);
                collect_files(&paths, &roots)
            };
            append_files(path, &capture.debug_files, &files)
        }
        GraphicsApi::Direct3D11 => {
            let capture = crate::d3d11::Capture::load(path, Verification::Structural)?;
            let files = {
                let records: Vec<d11::Record> = capture
                    .shaders
                    .iter()
                    .map(|(id, shader)| d11::Record::Shader {
                        id: *id,
                        shader: shader.clone(),
                    })
                    .collect();
                let paths = d3d11_paths(&records);
                collect_files(&paths, &roots)
            };
            append_files(path, &capture.debug_files, &files)
        }
        GraphicsApi::Vulkan | GraphicsApi::OpenGL => Ok(()),
    }
}
