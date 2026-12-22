use std::path::Path;

use lampas_metal::file::Capture;

use crate::adapter::Error;
use crate::adapter::format::short;

fn metal_error(message: impl Into<String>) -> Error {
    Error::Metal(lampas_metal::file::Error::Metal(message.into()))
}

pub fn meshstage_meshlets_report(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<(String, crate::view::GeometryView), Error> {
    let extraction = lampas_metal::meshstage_capture(capture, frame, event)
        .map_err(|error| metal_error(format!("mesh shader capture: {error}")))?;
    let mut geometry = lampas_frame::meshgeom::decode_mesh(
        &extraction.plan.mesh_output,
        &extraction.mesh_bytes,
        extraction.meshlets,
    )
    .map_err(|error| metal_error(format!("mesh shader capture decode: {error}")))?;
    geometry.event = event;
    let out = crate::adapter::query_report::mesh_geometry_text(&geometry);
    let view = crate::view::GeometryView::mesh(event, &geometry);
    Ok((out, view))
}

pub fn meshstage_meshlets_text(capture: &Capture, frame: u32, event: u32) -> Result<String, Error> {
    Ok(meshstage_meshlets_report(capture, frame, event)?.0)
}

pub fn meshstage_analysis(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<lampas_frame::meshgeom::MeshAnalysis, Error> {
    let extraction = lampas_metal::meshstage_capture(capture, frame, event)
        .map_err(|error| metal_error(format!("mesh shader capture: {error}")))?;
    let geometry = lampas_frame::meshgeom::decode_mesh(
        &extraction.plan.mesh_output,
        &extraction.mesh_bytes,
        extraction.meshlets,
    )
    .map_err(|error| metal_error(format!("mesh shader capture decode: {error}")))?;
    Ok(geometry.analysis())
}

pub fn meshstage_export_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    out: &Path,
    force: bool,
) -> Result<(String, crate::view::GeometryExportView), Error> {
    use std::fmt::Write as _;
    let extraction = lampas_metal::meshstage_capture(capture, frame, event)
        .map_err(|error| metal_error(format!("mesh shader capture: {error}")))?;
    let mut geometry = lampas_frame::meshgeom::decode_mesh(
        &extraction.plan.mesh_output,
        &extraction.mesh_bytes,
        extraction.meshlets,
    )
    .map_err(|error| metal_error(format!("mesh shader capture decode: {error}")))?;
    geometry.event = event;
    let export = lampas_frame::meshgeom::decode_export_mesh(&geometry)
        .ok_or_else(|| metal_error("the mesh shader exposes no position output to export"))?;
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let bytes = text_obj.len() as u64;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "wrote {} {} obj vertices={} primitives={} meshlets={}",
        out.display(),
        crate::adapter::format::bytes(bytes),
        export.position.len(),
        export.primitive.len(),
        extraction.meshlets
    );
    Ok((
        text,
        crate::view::GeometryExportView {
            path: out.display().to_string(),
            bytes,
            vertices: export.position.len(),
            primitives: export.primitive.len(),
            stage: Some("mesh".to_owned()),
            meshlets: Some(extraction.meshlets as usize),
            ..Default::default()
        },
    ))
}

pub fn meshstage_payload_text(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<Option<String>, Error> {
    use std::fmt::Write as _;
    let extraction = lampas_metal::meshstage_capture(capture, frame, event)
        .map_err(|error| metal_error(format!("mesh shader capture: {error}")))?;
    let Some(object) = extraction.plan.object_output.as_ref() else {
        return Ok(None);
    };
    let mut out = format!("event {} payload\n", event);
    for group in 0..extraction.object_groups.min(64) {
        let values =
            lampas_frame::meshgeom::decode_payload(object, &extraction.object_bytes, group);
        let counts_base = object.slot_offset(group) as usize + object.counts_offset as usize;
        let counts = extraction
            .object_bytes
            .get(counts_base..counts_base + 12)
            .map(|bytes| {
                (0..3)
                    .map(|component| {
                        u32::from_le_bytes(
                            bytes[component * 4..component * 4 + 4]
                                .try_into()
                                .expect("four bytes"),
                        )
                    })
                    .collect::<Vec<u32>>()
            })
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "group {group} grid={}",
            counts
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
        for (leaf, values) in object.payload_leaf.iter().zip(values.iter()) {
            let shown = values
                .iter()
                .map(|value| short(*value))
                .collect::<Vec<_>>()
                .join(",");
            let _ = writeln!(out, "  +{} {}", leaf.offset, shown);
        }
    }
    Ok(Some(out))
}
