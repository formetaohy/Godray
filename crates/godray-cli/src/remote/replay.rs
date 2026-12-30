use std::sync::atomic::{AtomicU64, Ordering};

use godray_core::CaptureEnvironment;

use crate::Error;
use crate::forward::{Plan, RemoteLayout};

use super::Host;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn execute(
    recorded: &CaptureEnvironment,
    command: &crate::Command,
    frame: Option<u32>,
    host: &Host,
) -> Result<String, Error> {
    let token = format!(
        "r{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let plan = Plan::of(command, frame, &token, RemoteLayout::Relay)?;
    super::forward(host, plan, Some(recorded))
}
