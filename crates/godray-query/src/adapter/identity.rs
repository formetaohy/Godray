use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_frame::diff::Catalog;

use crate::frame::normalize_resource_kind;

fn object_name(names: &BTreeMap<ObjectId, String>, id: ObjectId, fallback: &str) -> String {
    if !fallback.is_empty() {
        return fallback.to_owned();
    }
    names.get(&id).cloned().unwrap_or_default()
}

fn dedup(entries: Vec<(ObjectId, String, String)>) -> Vec<(ObjectId, String, String)> {
    let mut seen = BTreeSet::new();
    entries
        .into_iter()
        .filter(|(id, _, _)| seen.insert(*id))
        .collect()
}

pub fn vulkan_entries(capture: &godray_frame::Capture) -> Vec<(ObjectId, String, String)> {
    capture
        .objects
        .iter()
        .map(|entry| {
            (
                entry.id,
                entry.object.kind().name().to_owned(),
                entry.name.clone(),
            )
        })
        .collect()
}

pub fn direct3d_entries(
    capture: &godray_direct3d::file::Capture,
) -> Vec<(ObjectId, String, String)> {
    let mut entries = Vec::new();
    for resource in capture.resources.values() {
        entries.push((
            resource.id,
            resource.resource.kind.kind_name().to_owned(),
            object_name(&capture.names, resource.id, &resource.name),
        ));
    }
    entries.extend(capture.root_signatures.keys().map(|id| {
        (
            *id,
            "root signature".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.pipelines.keys().map(|id| {
        (
            *id,
            "pipeline".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.descriptor_heaps.keys().map(|id| {
        (
            *id,
            "descriptor heap".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(
        capture
            .heaps
            .keys()
            .map(|id| (*id, "heap".to_owned(), object_name(&capture.names, *id, ""))),
    );
    entries.extend(capture.query_heaps.keys().map(|id| {
        (
            *id,
            "query heap".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.command_signatures.keys().map(|id| {
        (
            *id,
            "command signature".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.state_objects.keys().map(|id| {
        (
            *id,
            "state object".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.meta_commands.keys().map(|id| {
        (
            *id,
            "meta command".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.protected_sessions.keys().map(|id| {
        (
            *id,
            "protected session".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.shader_cache_sessions.keys().map(|id| {
        (
            *id,
            "shader cache session".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.swapchains.keys().map(|id| {
        (
            *id,
            "swapchain".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.queues.keys().map(|id| {
        (
            *id,
            "queue".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.fences.keys().map(|id| {
        (
            *id,
            "fence".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.video_objects.keys().map(|id| {
        (
            *id,
            "video object".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.state_object_databases.keys().map(|id| {
        (
            *id,
            "state object database".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.psdb_bindings.keys().map(|id| {
        (
            *id,
            "psdb binding".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.protected_objects.values().map(|id| {
        (
            *id,
            "protected object".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    dedup(entries)
}

pub fn direct3d11_entries(
    capture: &godray_direct3d::d3d11::Capture,
) -> Vec<(ObjectId, String, String)> {
    let mut entries = Vec::new();
    for resource in capture.resources.values() {
        entries.push((
            resource.id,
            resource.resource.kind.kind_name().to_owned(),
            object_name(&capture.names, resource.id, ""),
        ));
    }
    for (id, shader) in &capture.shaders {
        entries.push((*id, "shader".to_owned(), shader.stage.name().to_owned()));
    }
    entries.extend(capture.input_layouts.keys().map(|id| {
        (
            *id,
            "input layout".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(
        capture
            .views
            .keys()
            .map(|id| (*id, "view".to_owned(), object_name(&capture.names, *id, ""))),
    );
    entries.extend(capture.states.keys().map(|id| {
        (
            *id,
            "state".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.class_linkages.iter().map(|id| {
        (
            *id,
            "class linkage".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.class_instances.keys().map(|id| {
        (
            *id,
            "class instance".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.queries.keys().map(|id| {
        (
            *id,
            "query".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.counters.keys().map(|id| {
        (
            *id,
            "counter".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.context_states.keys().map(|id| {
        (
            *id,
            "context state".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.fences.keys().map(|id| {
        (
            *id,
            "fence".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.command_lists.keys().map(|id| {
        (
            *id,
            "command list".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.swapchains.keys().map(|id| {
        (
            *id,
            "swapchain".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.video_objects.keys().map(|id| {
        (
            *id,
            "video object".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    dedup(entries)
}

pub fn metal_entries(capture: &godray_metal::file::Capture) -> Vec<(ObjectId, String, String)> {
    let mut entries = Vec::new();
    for resource in capture.resources.values() {
        entries.push((
            resource.id,
            resource.resource.kind.kind_name().to_owned(),
            object_name(&capture.names, resource.id, &resource.resource.name),
        ));
    }
    entries.extend(capture.libraries.keys().map(|id| {
        (
            *id,
            "library".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    for (id, function) in &capture.functions {
        entries.push((*id, "function".to_owned(), function.name.clone()));
    }
    entries.extend(capture.render_pipelines.keys().map(|id| {
        (
            *id,
            "render pipeline".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.compute_pipelines.keys().map(|id| {
        (
            *id,
            "compute pipeline".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.depth_stencil_states.keys().map(|id| {
        (
            *id,
            "depth stencil state".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.samplers.keys().map(|id| {
        (
            *id,
            "sampler".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.argument_tables.keys().map(|id| {
        (
            *id,
            "argument table".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.machine_learning_pipelines.keys().map(|id| {
        (
            *id,
            "machine learning pipeline".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.texture_views.keys().map(|id| {
        (
            *id,
            "texture view".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.texture_view_pools.keys().map(|id| {
        (
            *id,
            "texture view pool".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.residency_sets.keys().map(|id| {
        (
            *id,
            "residency set".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.heap_placements.keys().map(|id| {
        (
            *id,
            "heap placement".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.dynamic_libraries.keys().map(|id| {
        (
            *id,
            "dynamic library".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.function_descriptors.keys().map(|id| {
        (
            *id,
            "function descriptor".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.binary_functions.keys().map(|id| {
        (
            *id,
            "binary function".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.function_handles.keys().map(|id| {
        (
            *id,
            "function handle".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.pipeline_linking.keys().map(|id| {
        (
            *id,
            "pipeline linking".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.pipeline_specializations.keys().map(|id| {
        (
            *id,
            "pipeline specialization".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    entries.extend(capture.residency_set_states.keys().map(|id| {
        (
            *id,
            "residency set state".to_owned(),
            object_name(&capture.names, *id, ""),
        )
    }));
    dedup(entries)
}

fn normalized(entries: Vec<(ObjectId, String, String)>, presented: Option<ObjectId>) -> Catalog {
    let entries = dedup(
        entries
            .into_iter()
            .map(|(id, kind, name)| (id, normalize_resource_kind(&kind), name))
            .collect(),
    );
    Catalog::build(entries, presented)
}

pub fn vulkan(capture: &godray_frame::Capture, presented: Option<ObjectId>) -> Catalog {
    normalized(vulkan_entries(capture), presented)
}

pub fn direct3d(capture: &godray_direct3d::file::Capture, presented: Option<ObjectId>) -> Catalog {
    normalized(direct3d_entries(capture), presented)
}

pub fn direct3d11(
    capture: &godray_direct3d::d3d11::Capture,
    presented: Option<ObjectId>,
) -> Catalog {
    normalized(direct3d11_entries(capture), presented)
}

pub fn metal(capture: &godray_metal::file::Capture, presented: Option<ObjectId>) -> Catalog {
    normalized(metal_entries(capture), presented)
}
