use std::ffi::c_void;

#[derive(Default)]
pub(crate) struct NativeBuffers {
    pointers: Vec<Vec<*mut c_void>>,
    u32s: Vec<Vec<u32>>,
    blobs: Vec<Vec<u8>>,
}

impl NativeBuffers {
    pub(crate) fn pointer_array(&mut self, values: Vec<*mut c_void>) -> *mut *mut c_void {
        if values.is_empty() {
            return std::ptr::null_mut();
        }
        self.pointers.push(values);
        self.pointers
            .last_mut()
            .expect("pointer array was just pushed")
            .as_mut_ptr()
    }

    pub(crate) fn u32_array(&mut self, values: Vec<u32>) -> *mut u32 {
        if values.is_empty() {
            return std::ptr::null_mut();
        }
        self.u32s.push(values);
        self.u32s
            .last_mut()
            .expect("u32 array was just pushed")
            .as_mut_ptr()
    }

    pub(crate) fn blob(&mut self, data: Vec<u8>) -> (*mut c_void, u32) {
        if data.is_empty() {
            return (std::ptr::null_mut(), 0);
        }
        let len = data.len() as u32;
        self.blobs.push(data);
        (
            self.blobs
                .last_mut()
                .expect("blob was just pushed")
                .as_mut_ptr()
                .cast(),
            len,
        )
    }
}
