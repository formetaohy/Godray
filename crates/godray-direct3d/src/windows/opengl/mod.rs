pub(crate) mod gl;
mod hooks;
pub(crate) mod replay;
mod state;

use std::ffi::OsStr;
use std::sync::Mutex;
use std::sync::Once;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::core::{PCSTR, w};

use state::Settings;

static ATTACHED: Once = Once::new();

fn settings_from_environment() -> Option<Settings> {
    if std::env::var_os("GODRAY_CAPTURE").as_deref() != Some(OsStr::new("1")) {
        return None;
    }
    let _ = godray_control::control_directory()?;
    let _ = godray_control::global();
    Some(Settings {
        path: None,
        first: u32::MAX,
        last: 0,
        frames: 0,
        capture_id: None,
        max_bytes: None,
    })
}

fn resolve_export(module: HMODULE, name: &[u8]) -> Option<usize> {
    let mut text = name.to_vec();
    text.push(0);
    let address = unsafe { GetProcAddress(module, PCSTR(text.as_ptr())) }?;
    Some(address as usize)
}

pub(crate) fn attach() -> Result<(), String> {
    let Some(settings) = settings_from_environment() else {
        return Ok(());
    };
    let mut result = Ok(());
    ATTACHED.call_once(|| {
        let open_gl = match unsafe { LoadLibraryW(w!("opengl32.dll")) } {
            Ok(module) => module,
            Err(error) => {
                result = Err(format!("LoadLibraryW(opengl32.dll) failed: {error}"));
                return;
            }
        };
        let gdi = unsafe { GetModuleHandleW(w!("gdi32.dll")) }
            .or_else(|_| unsafe { LoadLibraryW(w!("gdi32.dll")) });
        let hooks = hooks::export_hooks();
        for &(library, name, _, slot) in &hooks {
            let module = if library == "opengl32.dll" {
                open_gl
            } else {
                match gdi {
                    Ok(module) => module,
                    Err(error) => {
                        result = Err(format!("gdi32.dll is unavailable: {error}"));
                        return;
                    }
                }
            };
            if let Some(original) = resolve_export(module, name) {
                let _ = slot.compare_exchange(
                    0,
                    original,
                    std::sync::atomic::Ordering::AcqRel,
                    std::sync::atomic::Ordering::Acquire,
                );
            }
        }
        let export_hooks: Vec<crate::windows::export::ExportHook> = hooks
            .iter()
            .filter(|&&(library, name, _, _)| {
                let module = if library == "opengl32.dll" {
                    open_gl
                } else {
                    match gdi {
                        Ok(module) => module,
                        Err(_) => return false,
                    }
                };
                resolve_export(module, name).is_some()
            })
            .map(
                |&(library, name, replacement, original)| crate::windows::export::ExportHook {
                    library,
                    name,
                    replacement,
                    original,
                },
            )
            .collect();
        let state = state::CaptureState::new(settings, open_gl.0);
        if !state::set_state(Mutex::new(state)) {
            result = Err("OpenGL capture state was already initialized".to_owned());
            return;
        }
        if let Err(message) = unsafe { crate::windows::export::install(&export_hooks) } {
            result = Err(message);
        }
    });
    result
}

pub(crate) fn import_hook_target(
    module: &[u8],
    name: &[u8],
) -> Option<(usize, &'static std::sync::atomic::AtomicUsize)> {
    hooks::import_hook_target(module, name)
}
