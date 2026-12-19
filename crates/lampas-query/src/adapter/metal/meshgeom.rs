use std::path::Path;

use lampas_metal::file::Capture;

use crate::adapter::Error;
use crate::adapter::format::{quote, short};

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
    let geometry = lampas_frame::meshgeom::decode_mesh(
        &extraction.plan.mesh_output,
        &extraction.mesh_bytes,
        extraction.meshlets,
    )
    .map_err(|error| metal_error(format!("mesh shader capture decode: {error}")))?;
    let out = meshlets_text(event, &geometry);
    let mut view = crate::view::GeometryView::mesh(event, &geometry);
    if let Some(mesh) = view.mesh.as_mut() {
        mesh.event = event;
    }
    Ok((out, view))
}

pub fn meshstage_meshlets_text(capture: &Capture, frame: u32, event: u32) -> Result<String, Error> {
    Ok(meshstage_meshlets_report(capture, frame, event)?.0)
}

fn meshlets_text(event: u32, geometry: &lampas_frame::meshgeom::MeshGeometry) -> String {
    use std::fmt::Write as _;
    let mut out = format!("event {} meshlets={}\n", event, geometry.meshlets.len());
    for column in &geometry.vertex_columns {
        let _ = writeln!(
            out,
            "vertexColumn name={} builtin={} components={}",
            quote(&column.name),
            column.built_in.clone().unwrap_or_else(|| "-".to_owned()),
            column.components
        );
    }
    for column in &geometry.primitive_columns {
        let _ = writeln!(
            out,
            "primitiveColumn name={} builtin={} components={}",
            quote(&column.name),
            column.built_in.clone().unwrap_or_else(|| "-".to_owned()),
            column.components
        );
    }
    for meshlet in &geometry.meshlets {
        let _ = writeln!(
            out,
            "meshlet {} vertices={} primitives={}",
            meshlet.meshlet, meshlet.vertex_count, meshlet.primitive_count
        );
        out.push_str("vertex");
        for column in &geometry.vertex_columns {
            out.push_str(&format!(" {}", column.name));
        }
        out.push('\n');
        for vertex in &meshlet.vertices {
            out.push_str(&vertex.vertex.to_string());
            for (column, values) in geometry.vertex_columns.iter().zip(vertex.values.iter()) {
                out.push(' ');
                let shown = usize::from(column.components).max(1);
                let parts: Vec<String> = values[..shown.min(values.len())]
                    .iter()
                    .map(|value| short(*value))
                    .collect();
                out.push_str(&parts.join(","));
            }
            out.push('\n');
        }
        out.push_str("primitive indices");
        for column in &geometry.primitive_columns {
            out.push_str(&format!(" {}", column.name));
        }
        out.push('\n');
        for primitive in &meshlet.primitives {
            out.push_str(&primitive.primitive.to_string());
            out.push(' ');
            out.push_str(
                &primitive
                    .indices
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            );
            for (column, values) in geometry
                .primitive_columns
                .iter()
                .zip(primitive.values.iter())
            {
                out.push(' ');
                let shown = usize::from(column.components).max(1);
                let parts: Vec<String> = values[..shown.min(values.len())]
                    .iter()
                    .map(|value| short(*value))
                    .collect();
                out.push_str(&parts.join(","));
            }
            if primitive.culled {
                out.push_str(" culled");
            }
            out.push('\n');
        }
    }
    out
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
