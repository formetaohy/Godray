use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use lampas_environment::Component;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                DestroyWindow(window);
                0
            }
            WM_DESTROY => {
                KEEP_RUNNING.store(false, Ordering::SeqCst);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

pub struct Window {
    pub handle: HWND,
}

impl Window {
    pub fn create() -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class_name = wide(&format!("lampas-probe-{}", std::process::id()));
            let class = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                return Err("RegisterClassW failed".to_owned());
            }
            let title = wide("lampas probe");
            let handle = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                64,
                64,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if handle.is_null() {
                return Err("CreateWindowExW failed".to_owned());
            }
            let mode = match std::env::var_os("LAMPAS_PROBE_SHOW") {
                Some(_) => SW_SHOWMINNOACTIVE,
                None => SW_HIDE,
            };
            ShowWindow(handle, mode);
            Ok(Self { handle })
        }
    }

    pub fn windows_handle(&self) -> windows::Win32::Foundation::HWND {
        windows::Win32::Foundation::HWND(self.handle)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.handle);
        }
    }
}

pub fn pump_messages() {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

pub fn running() -> bool {
    KEEP_RUNNING.load(Ordering::SeqCst)
}

pub fn frame_limit() -> Option<u32> {
    std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse().ok())
}

pub fn run(run: impl FnOnce() -> Result<(), String>) -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            ExitCode::FAILURE
        }
    }
}

pub fn d3d12_runtime_directory() -> Result<String, String> {
    let path = std::env::var_os("LAMPAS_PROBE_D3D12_RUNTIME")
        .or_else(|| std::env::var_os("LAMPAS_D3D12_RUNTIME"))
        .map(PathBuf::from)
        .or_else(|| {
            lampas_environment::configured_path(Component::D3d12)
                .ok()
                .flatten()
        })
        .ok_or_else(|| {
            "D3D12 runtime 1.621 not configured; run lampas init or set LAMPAS_D3D12_RUNTIME"
                .to_owned()
        })?;
    let directory = if path.is_file() {
        path.parent().map(PathBuf::from).unwrap_or_default()
    } else {
        path
    };
    let core = directory.join("D3D12Core.dll");
    if !core.is_file() {
        return Err(format!(
            "D3D12 runtime 1.621 not configured: {} is missing",
            core.display()
        ));
    }
    let mut text = directory.to_string_lossy().into_owned();
    if !text.ends_with('\\') && !text.ends_with('/') {
        text.push('\\');
    }
    Ok(text)
}
