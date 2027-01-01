use std::collections::{BTreeMap, BTreeSet};

use crate::frame::Capture;
use godray_model::vulkan::{
    CustomBorderColorEvent, CustomBorderColorOp, Object, SamplerCustomBorderColor,
};

use crate::error::Error;
use crate::federation::Federation;

pub fn explicit_border_color_indices(capture: &Capture) -> BTreeSet<u32> {
    let mut indices = BTreeSet::new();
    for event in &capture.border_color_events {
        if let CustomBorderColorOp::Register { index, .. } = event.op {
            indices.insert(index);
        }
    }
    for entry in capture.objects.iter() {
        if let Object::Sampler(sampler) = &entry.object
            && let Some(index) = sampler.custom_border_color_index
        {
            indices.insert(index);
        }
    }
    for write in &capture.host_descriptor_writes {
        for sampler in &write.samplers {
            if let Some(index) = sampler.custom_border_color_index {
                indices.insert(index);
            }
        }
    }
    indices
}

pub fn plan_private(federation: &Federation, capture: &Capture) {
    let explicit = explicit_border_color_indices(capture);
    for (_, realm) in federation.active_realms() {
        realm.plan_private_custom_border_colors(&explicit);
    }
}

pub fn border_color_targets(
    events: &[CustomBorderColorEvent],
    frame: u32,
    sequence: u64,
    realms: usize,
) -> Result<Vec<BTreeMap<u32, SamplerCustomBorderColor>>, Error> {
    let mut selected: Vec<&CustomBorderColorEvent> = events
        .iter()
        .filter(|event| {
            event.frame_index < frame || (event.frame_index == frame && event.sequence < sequence)
        })
        .collect();
    selected.sort_by_key(|event| (event.frame_index, event.sequence));
    let mut targets = vec![BTreeMap::new(); realms];
    for event in selected {
        let device = event.device as usize;
        let target = targets.get_mut(device).ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "custom border color event {} names captured device {}, but replay created only {realms} device realm(s)",
                event.sequence, event.device
            ))
        })?;
        match &event.op {
            CustomBorderColorOp::Register { index, color } => {
                target.insert(*index, *color);
            }
            CustomBorderColorOp::Unregister { index } => {
                target.remove(index);
            }
        }
    }
    Ok(targets)
}

pub fn sync_to(
    federation: &Federation,
    capture: &Capture,
    frame: u32,
    sequence: u64,
) -> Result<(), Error> {
    let targets = border_color_targets(
        &capture.border_color_events,
        frame,
        sequence,
        federation.realms.len(),
    )?;
    for index in federation.active_indices() {
        federation
            .realm(index)
            .sync_custom_border_colors(&targets[index])?;
    }
    Ok(())
}

pub fn apply_before(federation: &Federation, capture: &Capture, frame: u32) -> Result<(), Error> {
    sync_to(federation, capture, frame, 0)
}
