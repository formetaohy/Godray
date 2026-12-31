use std::collections::BTreeMap;

use godray_direct3d::opengl::Capture;
use godray_shader::access_trace::DynamicAccess;

use crate::adapter::Error;

pub fn probe_event(_capture: &Capture, _frame: u32, _event: u32) -> Result<DynamicAccess, Error> {
    Ok(DynamicAccess::default())
}

pub fn probe_frame(_capture: &Capture, _frame: u32) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    Ok(BTreeMap::new())
}

pub fn probe_events(
    _capture: &Capture,
    _frame: u32,
    _events: &[u32],
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    Ok(BTreeMap::new())
}
