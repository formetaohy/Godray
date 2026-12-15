use std::collections::{BTreeMap, BTreeSet};

use lampas_frame::Capture;
use lampas_model::vulkan::{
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
    for realm in &federation.realms {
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
    for (index, target) in targets.iter().enumerate() {
        federation.realm(index).sync_custom_border_colors(target)?;
    }
    Ok(())
}

pub fn apply_before(federation: &Federation, capture: &Capture, frame: u32) -> Result<(), Error> {
    sync_to(federation, capture, frame, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::vulkan::{CustomBorderColorEvent, CustomBorderColorOp};

    fn register(
        sequence: u64,
        frame_index: u32,
        device: u32,
        index: u32,
        seed: u32,
    ) -> CustomBorderColorEvent {
        CustomBorderColorEvent {
            sequence,
            frame_index,
            device,
            op: CustomBorderColorOp::Register {
                index,
                color: SamplerCustomBorderColor {
                    color: [seed, 0, 0, 0],
                    format: 109,
                },
            },
        }
    }

    fn unregister(
        sequence: u64,
        frame_index: u32,
        device: u32,
        index: u32,
    ) -> CustomBorderColorEvent {
        CustomBorderColorEvent {
            sequence,
            frame_index,
            device,
            op: CustomBorderColorOp::Unregister { index },
        }
    }

    #[test]
    fn targets_replay_register_unregister_timeline_by_sequence() {
        let events = [
            register(1, 1, 0, 3, 10),
            register(5, 2, 0, 4, 20),
            unregister(3, 1, 0, 3),
            register(7, 2, 0, 3, 30),
        ];
        let frame1 = border_color_targets(&events, 1, u64::MAX, 1).unwrap();
        assert_eq!(frame1[0].len(), 0);
        let frame2_early = border_color_targets(&events, 2, 6, 1).unwrap();
        assert_eq!(frame2_early[0].len(), 1);
        assert_eq!(frame2_early[0][&4].color[0], 20);
        let frame2_late = border_color_targets(&events, 2, 8, 1).unwrap();
        assert_eq!(frame2_late[0].len(), 2);
        assert_eq!(frame2_late[0][&3].color[0], 30);
        assert_eq!(frame2_late[0][&4].color[0], 20);
    }

    #[test]
    fn targets_partition_shared_index_per_device() {
        let events = [
            register(2, 1, 0, 1, 11),
            register(4, 1, 1, 1, 22),
            unregister(6, 1, 0, 1),
        ];
        let before_last = border_color_targets(&events, 1, 5, 2).unwrap();
        assert_eq!(before_last[0][&1].color[0], 11);
        assert_eq!(before_last[1][&1].color[0], 22);
        let after = border_color_targets(&events, 1, 7, 2).unwrap();
        assert!(after[0].is_empty());
        assert_eq!(after[1][&1].color[0], 22);
    }

    #[test]
    fn targets_keep_prior_frames_registered() {
        let events = [register(1, 1, 0, 2, 5), unregister(3, 2, 0, 2)];
        let frame2_before = border_color_targets(&events, 2, 2, 1).unwrap();
        assert_eq!(frame2_before[0][&2].color[0], 5);
        let frame2_after = border_color_targets(&events, 2, 4, 1).unwrap();
        assert!(frame2_after[0].is_empty());
    }

    #[test]
    fn targets_reject_unknown_device() {
        let events = [register(1, 1, 3, 0, 1)];
        assert!(matches!(
            border_color_targets(&events, 1, 2, 1),
            Err(Error::UnsupportedCapture(_))
        ));
    }
}
