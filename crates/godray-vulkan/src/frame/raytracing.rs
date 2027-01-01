use godray_core::ObjectId;
use godray_model::vulkan::object::LIBRARY_FLAG;
use godray_model::vulkan::{Object, PipelineStage, RayTracingPipeline, SHADER_UNUSED, ShaderGroup};
use thiserror::Error;

use crate::frame::Capture;

const MAX_LIBRARY_DEPTH: usize = 64;

#[derive(Debug, Error)]
pub enum Error {
    #[error("ray tracing pipeline references missing library pipeline {0}")]
    MissingLibrary(u32),
    #[error("ray tracing pipeline library {0} is not a ray tracing pipeline")]
    NotRayTracingPipeline(u32),
    #[error("ray tracing pipeline library cycle includes pipeline {0}")]
    LibraryCycle(u32),
    #[error("ray tracing pipeline links more shader stages or groups than fit a handle index")]
    Overflow,
    #[error("ray tracing pipeline libraries nest past {MAX_LIBRARY_DEPTH} levels")]
    Depth,
}

#[derive(Clone, Debug)]
pub struct RayTracingLayout {
    pub stages: Vec<PipelineStage>,
    pub groups: Vec<ShaderGroup>,
}

fn rebase_group(group: &mut ShaderGroup, base: u32) -> Result<(), Error> {
    for reference in [
        &mut group.general,
        &mut group.closest_hit,
        &mut group.any_hit,
        &mut group.intersection,
    ] {
        if *reference != SHADER_UNUSED {
            *reference = reference.checked_add(base).ok_or(Error::Overflow)?;
        }
    }
    Ok(())
}

fn collect(
    capture: &Capture,
    pipeline: &RayTracingPipeline,
    active: &mut Vec<ObjectId>,
    depth: usize,
) -> Result<RayTracingLayout, Error> {
    if depth >= MAX_LIBRARY_DEPTH {
        return Err(Error::Depth);
    }
    let mut layout = RayTracingLayout {
        stages: pipeline.stages.clone(),
        groups: pipeline.groups.clone(),
    };
    for library in &pipeline.libraries {
        if active.contains(library) {
            return Err(Error::LibraryCycle(library.raw()));
        }
        let entry = capture
            .objects
            .get(*library)
            .ok_or_else(|| Error::MissingLibrary(library.raw()))?;
        let Object::RayTracingPipeline(library_pipeline) = &entry.object else {
            return Err(Error::NotRayTracingPipeline(library.raw()));
        };
        active.push(*library);
        let child = collect(capture, library_pipeline, active, depth + 1);
        active.pop();
        let child = child?;
        let base = u32::try_from(layout.stages.len()).map_err(|_| Error::Overflow)?;
        layout.stages.extend(child.stages);
        layout.groups.reserve(child.groups.len());
        for mut group in child.groups {
            rebase_group(&mut group, base)?;
            layout.groups.push(group);
        }
    }
    Ok(layout)
}

pub fn layout(capture: &Capture, pipeline: &RayTracingPipeline) -> Result<RayTracingLayout, Error> {
    collect(capture, pipeline, &mut Vec::new(), 0)
}

pub fn flatten(
    capture: &Capture,
    pipeline: &RayTracingPipeline,
) -> Result<RayTracingPipeline, Error> {
    let resolved = layout(capture, pipeline)?;
    let mut flattened = pipeline.clone();
    flattened.stages = resolved.stages;
    flattened.groups = resolved.groups;
    flattened.libraries.clear();
    flattened.library_interface = None;
    flattened.flags &= !LIBRARY_FLAG;
    Ok(flattened)
}
