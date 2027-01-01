pub mod api;
pub mod binary;
pub mod environment;
#[cfg(windows)]
pub mod hook;
pub mod id;
pub mod overdraw;
pub mod stack;
pub mod version;

pub use api::GraphicsApi;
pub use environment::{Architecture, CaptureEnvironment, DeviceIdentity, OperatingSystem};
pub use id::{EventId, ObjectAllocator, ObjectId, ObjectKind};
pub use stack::{
    CallStack, StackAddresses, StackFrame, capture, capture_addresses, pin_current_module,
    resolve_addresses,
};
pub use version::VERSION;
