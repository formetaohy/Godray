#![cfg(target_os = "android")]

use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr;
use std::sync::{Arc, Mutex};

use jni_sys::{JNIEnv, JNINativeInterface_, jobject, jvalue};
use ndk_sys::ANativeActivity;

struct ActivityState {
    activity: Mutex<Option<usize>>,
}

unsafe fn clear_exception(env: *mut JNIEnv, table: &JNINativeInterface_) {
    if let Some(check) = table.ExceptionCheck
        && unsafe { check(env) } != 0
        && let Some(clear) = table.ExceptionClear
    {
        unsafe {
            clear(env);
        }
    }
}

unsafe fn intent_string_extra(env: *mut JNIEnv, activity: jobject, key: &str) -> Option<String> {
    if env.is_null() || activity.is_null() {
        return None;
    }
    let table = unsafe { &**env };
    let get_object_class = table.GetObjectClass?;
    let get_method_id = table.GetMethodID?;
    let call_object_method = table.CallObjectMethodA?;
    let find_class = table.FindClass?;
    let new_string_utf = table.NewStringUTF?;
    let get_chars = table.GetStringUTFChars?;
    let release_chars = table.ReleaseStringUTFChars?;
    let delete_local = table.DeleteLocalRef?;
    let get_intent_name = CString::new("getIntent").ok()?;
    let get_intent_signature = CString::new("()Landroid/content/Intent;").ok()?;
    let intent_class_name = CString::new("android/content/Intent").ok()?;
    let get_extra_name = CString::new("getStringExtra").ok()?;
    let get_extra_signature = CString::new("(Ljava/lang/String;)Ljava/lang/String;").ok()?;
    let key_text = CString::new(key).ok()?;
    unsafe {
        let activity_class = get_object_class(env, activity);
        if activity_class.is_null() {
            clear_exception(env, table);
            return None;
        }
        let get_intent = get_method_id(
            env,
            activity_class,
            get_intent_name.as_ptr(),
            get_intent_signature.as_ptr(),
        );
        delete_local(env, activity_class);
        if get_intent.is_null() {
            clear_exception(env, table);
            return None;
        }
        let intent = call_object_method(env, activity, get_intent, ptr::null());
        if intent.is_null() {
            clear_exception(env, table);
            return None;
        }
        let intent_class = find_class(env, intent_class_name.as_ptr());
        if intent_class.is_null() {
            clear_exception(env, table);
            delete_local(env, intent);
            return None;
        }
        let get_extra = get_method_id(
            env,
            intent_class,
            get_extra_name.as_ptr(),
            get_extra_signature.as_ptr(),
        );
        delete_local(env, intent_class);
        if get_extra.is_null() {
            clear_exception(env, table);
            delete_local(env, intent);
            return None;
        }
        let key_java = new_string_utf(env, key_text.as_ptr());
        if key_java.is_null() {
            clear_exception(env, table);
            delete_local(env, intent);
            return None;
        }
        let argument = jvalue { l: key_java };
        let value = call_object_method(env, intent, get_extra, &argument);
        delete_local(env, key_java);
        delete_local(env, intent);
        if value.is_null() {
            clear_exception(env, table);
            return None;
        }
        let chars = get_chars(env, value, ptr::null_mut());
        if chars.is_null() {
            clear_exception(env, table);
            delete_local(env, value);
            return None;
        }
        let text = CStr::from_ptr(chars as *const c_char)
            .to_string_lossy()
            .into_owned();
        release_chars(env, value, chars);
        delete_local(env, value);
        Some(text)
    }
}

fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn publish(path: &Path, bytes: &[u8]) {
    if fs::write(path, bytes).is_ok() {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
    }
}

fn publish_status(files: &Path, token: &str, code: i32) {
    let temporary = files.join(format!("{token}.status.tmp"));
    let status = files.join(format!("{token}.status"));
    if fs::write(&temporary, format!("{code}\n")).is_ok() {
        let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o644));
        let _ = fs::rename(&temporary, &status);
    }
}

fn publish_job_error(files: &Path, token: &str, message: &str) {
    publish(&files.join(format!("{token}.stdout")), &[]);
    publish(
        &files.join(format!("{token}.stderr")),
        format!("error {message}\n").as_bytes(),
    );
    publish_status(files, token, 1);
}

fn publish_error_marker(files: &Path, message: &str) {
    publish(
        &files.join(".godray-error"),
        format!("{message}\n").as_bytes(),
    );
}

fn run_job(files: &Path, token: Option<&str>, action: Option<&str>) {
    let _ = fs::create_dir_all(files);
    let Some(token) = token.filter(|value| valid_token(value)) else {
        publish_error_marker(files, "missing or invalid replay token");
        return;
    };
    publish(&files.join(format!("{token}.started")), &[]);
    if action == Some("init") {
        publish_status(files, token, 0);
        return;
    }
    let args_path = files.join(format!("{token}.args"));
    let args = match fs::read_to_string(&args_path) {
        Ok(text) => text,
        Err(error) => {
            publish_job_error(
                files,
                token,
                &format!("cannot read replay arguments: {error}"),
            );
            return;
        }
    };
    let mut argv = vec!["godray".to_owned()];
    argv.extend(args.lines().map(str::to_owned));
    let outcome = godray_cli::embed::run_embedded(&argv);
    publish(&files.join(format!("{token}.stdout")), &outcome.stdout);
    publish(&files.join(format!("{token}.stderr")), &outcome.stderr);
    publish_status(files, token, outcome.code);
}

fn finish_activity(state: &ActivityState) {
    let mut guard = match state.activity.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(activity) = guard.take() {
        unsafe {
            ndk_sys::ANativeActivity_finish(activity as *mut ANativeActivity);
        }
    }
}

unsafe extern "C" fn on_destroy(activity: *mut ANativeActivity) {
    if activity.is_null() {
        return;
    }
    let instance = unsafe { (*activity).instance };
    if instance.is_null() {
        return;
    }
    unsafe {
        (*activity).instance = ptr::null_mut();
    }
    let state = unsafe { Arc::from_raw(instance as *const ActivityState) };
    let mut guard = match state.activity.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    *guard = None;
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ANativeActivity_onCreate(
    activity: *mut ANativeActivity,
    _saved_state: *mut c_void,
    _saved_state_size: usize,
) {
    if activity.is_null() {
        return;
    }
    let state = Arc::new(ActivityState {
        activity: Mutex::new(Some(activity as usize)),
    });
    let stored = Arc::into_raw(Arc::clone(&state));
    unsafe {
        (*activity).instance = stored as *mut c_void;
        if let Some(callbacks) = (*activity).callbacks.as_mut() {
            callbacks.onDestroy = Some(on_destroy);
        }
    }
    let external = unsafe { (*activity).externalDataPath };
    if external.is_null() {
        finish_activity(&state);
        return;
    }
    let files = unsafe { CStr::from_ptr(external) }
        .to_string_lossy()
        .into_owned();
    let env = unsafe { (*activity).env };
    let activity_object = unsafe { (*activity).clazz };
    let token = unsafe { intent_string_extra(env, activity_object, "token") };
    let action = unsafe { intent_string_extra(env, activity_object, "action") };
    let worker_state = Arc::clone(&state);
    let worker_files = files.clone();
    let spawned = std::thread::Builder::new()
        .name("godray-replay".to_owned())
        .stack_size(16 << 20)
        .spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                run_job(
                    Path::new(&worker_files),
                    token.as_deref(),
                    action.as_deref(),
                );
            }));
            if result.is_err() {
                publish_error_marker(Path::new(&worker_files), "Android replay helper panicked");
            }
            finish_activity(&worker_state);
        });
    if spawned.is_err() {
        publish_error_marker(Path::new(&files), "cannot start Android replay thread");
        finish_activity(&state);
    }
}
