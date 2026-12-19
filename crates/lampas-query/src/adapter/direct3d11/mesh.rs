#[cfg(windows)]
use std::fmt::Write as _;
use std::path::Path;

use lampas_direct3d::d3d11::Capture;

use super::super::Error;

#[cfg(windows)]
fn stream_topology(
    primitive: lampas_direct3d::windows::mesh_d3d11::StreamPrimitiveKind,
) -> lampas_frame::streamgeom::StreamTopology {
    use lampas_direct3d::windows::mesh_d3d11::StreamPrimitiveKind;
    use lampas_frame::streamgeom::StreamTopology;
    match primitive {
        StreamPrimitiveKind::Point => StreamTopology::PointList,
        StreamPrimitiveKind::Line => StreamTopology::LineList,
        StreamPrimitiveKind::Triangle => StreamTopology::TriangleList,
    }
}

#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
pub fn export_obj_text(
    _capture: &Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
    _instance: u32,
    _out: &Path,
    _stage: crate::geometry::ExportStage,
    _cage: bool,
    _force: bool,
) -> Result<(String, crate::view::GeometryExportView), Error> {
    Err(Error::UnsupportedQuery(
        "Direct3D 11 post-transform mesh export requires a Windows device".to_owned(),
    ))
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn export_obj_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    instance: u32,
    out: &Path,
    stage: crate::geometry::ExportStage,
    cage: bool,
    force: bool,
) -> Result<(String, crate::view::GeometryExportView), Error> {
    let requested = if cage {
        Some(lampas_shader::reflect::ShaderStage::TessellationControl)
    } else {
        stage.shader_stage()
    };
    let cage = cage || requested == Some(lampas_shader::reflect::ShaderStage::TessellationControl);
    let extractions =
        lampas_direct3d::windows::capture_meshes_d3d11(capture, frame, event, validate, requested)
            .map_err(|error| Error::UnsupportedQuery(format!("post-transform capture: {error}")))?;
    if extractions.is_empty() {
        return Err(Error::UnsupportedQuery(format!(
            "event {event} issues no draw"
        )));
    }
    let draw_count = extractions.len();
    let mut merged: Option<lampas_frame::vsgeom::ExportMesh> = None;
    let mut kind: Option<lampas_direct3d::windows::mesh_d3d11::StreamPrimitiveKind> = None;
    let mut mixed = false;
    let mut instances = 0u32;
    let mut export_stage: Option<&'static str> = None;
    let mut mixed_stage = false;
    for extraction in &extractions {
        if instance >= extraction.instances {
            return Err(Error::UnsupportedQuery(format!(
                "event {event} draws {} instance(s); pass --instance with a value below {}",
                extraction.instances, extraction.instances
            )));
        }
        instances = instances.saturating_add(extraction.instances);
        match export_stage {
            None => export_stage = Some(extraction.stage),
            Some(existing) if existing != extraction.stage => mixed_stage = true,
            Some(_) => {}
        }
        match kind {
            None => kind = Some(extraction.primitive.kind),
            Some(existing) if existing != extraction.primitive.kind => mixed = true,
            Some(_) => {}
        }
        let output = lampas_frame::streamgeom::stream_vertex_output(
            &extraction.signature,
            &extraction.layout,
        );
        let export = if cage {
            let control_points = extraction.cage_control_points.ok_or_else(|| {
                Error::UnsupportedQuery(
                    "Direct3D 11 control cage capture carries no control point count".to_owned(),
                )
            })?;
            lampas_frame::streamgeom::decode_control_cage(
                &output,
                &extraction.bytes,
                extraction.vertices,
                control_points,
                extraction.instances,
                instance,
            )
            .map_err(|error| Error::UnsupportedQuery(format!("control cage export: {error}")))?
        } else {
            lampas_frame::streamgeom::decode_stream_mesh(
                &output,
                &extraction.bytes,
                extraction.vertices,
                stream_topology(extraction.primitive.kind),
                extraction.vertices_per_instance,
                extraction.instances,
                instance,
            )
            .map_err(|error| Error::UnsupportedQuery(format!("stream mesh export: {error}")))?
        };
        match &mut merged {
            Some(merged) => merged.append(export),
            None => merged = Some(export),
        }
    }
    let export = merged.expect("mesh captures are not empty");
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let bytes = text_obj.len() as u64;
    let mut text = String::new();
    let kind = if mixed {
        "mixed"
    } else {
        match kind.expect("mesh captures carry a primitive kind") {
            lampas_direct3d::windows::mesh_d3d11::StreamPrimitiveKind::Point => "point",
            lampas_direct3d::windows::mesh_d3d11::StreamPrimitiveKind::Line => "line",
            lampas_direct3d::windows::mesh_d3d11::StreamPrimitiveKind::Triangle => "triangle",
        }
    };
    let mode = if cage { "cage" } else { "mesh" };
    let stage_name = if mixed_stage {
        "mixed"
    } else {
        export_stage.unwrap_or("vertex")
    };
    let draws = if draw_count > 1 {
        format!(" draws={draw_count}")
    } else {
        String::new()
    };
    let _ = writeln!(
        text,
        "wrote {} {} obj vertices={} primitives={} stream={} instances={} instance={instance} {mode}{draws} stage={stage_name}",
        out.display(),
        crate::adapter::format::bytes(bytes),
        export.position.len(),
        export.primitive.len(),
        kind,
        instances
    );
    Ok((
        text,
        crate::view::GeometryExportView {
            path: out.display().to_string(),
            bytes,
            vertices: export.position.len(),
            primitives: export.primitive.len(),
            mode: Some(mode.to_owned()),
            stage: Some(stage_name.to_owned()),
            instance: Some(instance),
            instances: Some(instances),
            draws: (draw_count > 1).then_some(draw_count),
            stream: Some(kind.to_owned()),
            ..Default::default()
        },
    ))
}
