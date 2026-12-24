use std::path::Path;

use godray_query::{EventFilter, SyncFilter};

use crate::Error;

pub(crate) fn validate_event_filter(
    path: &Path,
    filter: &EventFilter,
    mut resource_exists: impl FnMut(u32) -> bool,
    mut pipeline_exists: impl FnMut(u32) -> bool,
) -> Result<(), Error> {
    for &resource in &filter.resources {
        if !resource_exists(resource) {
            return Err(Error::MissingResource {
                path: path.to_path_buf(),
                resource,
            });
        }
    }
    for &pipeline in &filter.pipelines {
        if !pipeline_exists(pipeline) {
            return Err(Error::MissingPipeline {
                path: path.to_path_buf(),
                pipeline,
            });
        }
    }
    Ok(())
}

pub(crate) fn validate_sync_filter(
    path: &Path,
    filter: &SyncFilter,
    mut resource_exists: impl FnMut(u32) -> bool,
    mut event_exists: impl FnMut(u32) -> bool,
) -> Result<(), Error> {
    if let Some(resource) = filter.resource
        && !resource_exists(resource)
    {
        return Err(Error::MissingResource {
            path: path.to_path_buf(),
            resource,
        });
    }
    for event in [filter.event, filter.from, filter.to].into_iter().flatten() {
        if !event_exists(event) {
            return Err(Error::MissingEvent {
                path: path.to_path_buf(),
                event,
            });
        }
    }
    Ok(())
}
