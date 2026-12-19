pub mod constants;
pub mod history;
pub mod mesh;
pub mod model;
pub mod reflection;
pub mod report;
pub mod sampling;

pub use crate::adapter::direct3d::fault_report_text;
pub use crate::adapter::direct3d::instrumentation_text;
pub use constants::constants_text;
pub use history::history_text;
pub use model::{command_contains_draw, command_description, is_draw_command, visit_expanded};
pub use reflection::reflection_text;
pub use report::*;
