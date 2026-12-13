use crate::io::CapturePayload;

pub fn submit(payload: CapturePayload) {
    crate::io::write_reported(payload);
}

pub fn shutdown() {
    crate::readback::shutdown();
}

pub fn register_exit() {
    #[cfg(unix)]
    {
        static REGISTERED: std::sync::Once = std::sync::Once::new();
        REGISTERED.call_once(|| {
            extern "C" fn join_at_exit() {
                shutdown();
            }
            unsafe {
                libc::atexit(join_at_exit);
            }
        });
    }
    #[cfg(windows)]
    {
        use std::sync::Once;

        static REGISTERED: Once = Once::new();
        REGISTERED.call_once(|| {
            extern "C" fn join_at_exit() {
                shutdown();
            }
            unsafe extern "C" {
                fn atexit(callback: extern "C" fn()) -> std::ffi::c_int;
            }
            unsafe {
                atexit(join_at_exit);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn exit_registration_is_idempotent() {
        super::register_exit();
        super::register_exit();
    }
}
