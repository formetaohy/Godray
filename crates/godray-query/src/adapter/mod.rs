pub mod acceleration;
pub mod content;
pub(crate) mod debug;
pub mod direct3d;
pub mod direct3d11;
pub mod error;
pub mod format;
pub(crate) mod geometry_contents;
mod history;
pub mod identity;
pub mod io;
mod names;
pub mod opengl;
pub mod query_report;
pub mod selection;
pub mod shader_access;
pub mod shader_text;
pub mod texture;
pub mod vulkan;

pub use error::Error;
pub use selection::{AspectChoice, Selection};
pub use shader_text::ShaderText;

pub(crate) fn written_before(
    events: &[crate::Event],
    event: u32,
) -> std::collections::BTreeSet<godray_core::ObjectId> {
    let mut written = std::collections::BTreeSet::new();
    for candidate in events {
        if candidate.id >= event {
            continue;
        }
        for access in &candidate.accesses {
            if access.access.is_write() {
                written.insert(access.resource);
            }
        }
    }
    written
}

pub(crate) fn d3d_diagnostics_report(
    faults: &[godray_model::direct3d::D3dFaultReport],
    diagnostics: &[godray_model::DiagnosticMessage],
    frame: u32,
    filter: &crate::diagnostics::DiagnosticFilter,
) -> crate::diagnostics::DiagnosticsView {
    let faults: Vec<crate::diagnostics::FaultSource> = faults
        .iter()
        .enumerate()
        .map(|(index, fault)| crate::diagnostics::FaultSource {
            index,
            frame: fault.frame,
            event: fault.event,
            operation: fault.operation.clone(),
            description: format!(
                "{} 0x{:08x}",
                crate::adapter::direct3d::fault::reason_name(fault.reason),
                fault.reason as u32
            ),
        })
        .collect();
    crate::diagnostics::diagnostics_view(frame, diagnostics.to_vec(), &faults, filter)
}

pub(crate) fn push_access(
    out: &mut Vec<crate::ResourceAccess>,
    resource: godray_core::ObjectId,
    access: crate::Access,
) {
    if resource.is_none() {
        return;
    }
    if let Some(existing) = out
        .iter_mut()
        .find(|candidate| candidate.resource == resource)
    {
        existing.access = existing.access.merge(access);
    } else {
        out.push(crate::ResourceAccess { resource, access });
    }
}
