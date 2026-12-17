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
    _cage: bool,
    _force: bool,
) -> Result<String, Error> {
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
    cage: bool,
    force: bool,
) -> Result<String, Error> {
    let extraction =
        lampas_direct3d::windows::capture_mesh_d3d11(capture, frame, event, validate, cage)
            .map_err(|error| Error::UnsupportedQuery(format!("post-transform capture: {error}")))?;
    if instance >= extraction.instances {
        return Err(Error::UnsupportedQuery(format!(
            "event {event} draws {} instance(s); pass --instance with a value below {}",
            extraction.instances, extraction.instances
        )));
    }
    let output =
        lampas_frame::streamgeom::stream_vertex_output(&extraction.signature, &extraction.layout);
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
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let mut text = String::new();
    let kind = match extraction.primitive.kind {
        lampas_direct3d::windows::mesh_d3d11::StreamPrimitiveKind::Point => "point",
        lampas_direct3d::windows::mesh_d3d11::StreamPrimitiveKind::Line => "line",
        lampas_direct3d::windows::mesh_d3d11::StreamPrimitiveKind::Triangle => "triangle",
    };
    let mode = if cage { "cage" } else { "mesh" };
    let _ = writeln!(
        text,
        "wrote {} {} obj vertices={} primitives={} stream={} instances={} instance={instance} {mode}",
        out.display(),
        crate::adapter::format::bytes(text_obj.len() as u64),
        export.position.len(),
        export.primitive.len(),
        kind,
        extraction.instances
    );
    Ok(text)
}
