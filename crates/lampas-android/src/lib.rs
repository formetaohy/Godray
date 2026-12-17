#![cfg(target_os = "android")]

use std::ffi::CStr;
use std::fs;

use jni_sys::{JNI_FALSE, JNIEnv, jclass, jint, jobjectArray, jstring};
use lampas_cli::embed::run_embedded;

unsafe fn read_string(env: *mut JNIEnv, value: jstring) -> Option<String> {
    if env.is_null() || value.is_null() {
        return None;
    }
    let table = unsafe { &**env };
    let get = table.GetStringUTFChars?;
    let release = table.ReleaseStringUTFChars?;
    let mut is_copy = JNI_FALSE;
    let chars = unsafe { get(env, value, &mut is_copy) };
    if chars.is_null() {
        return None;
    }
    let text = unsafe { CStr::from_ptr(chars) }
        .to_string_lossy()
        .into_owned();
    unsafe {
        release(env, value, chars);
    }
    Some(text)
}

unsafe fn read_arguments(env: *mut JNIEnv, array: jobjectArray) -> Option<Vec<String>> {
    if env.is_null() || array.is_null() {
        return None;
    }
    let table = unsafe { &**env };
    let length = table.GetArrayLength?;
    let element = table.GetObjectArrayElement?;
    let delete = table.DeleteLocalRef?;
    let len = unsafe { length(env, array) };
    if len < 0 {
        return None;
    }
    let count = usize::try_from(len).ok()?;
    let mut arguments = Vec::with_capacity(count);
    for index in 0..len {
        let value = unsafe { element(env, array, index) };
        if value.is_null() {
            return None;
        }
        let text = unsafe { read_string(env, value) };
        unsafe {
            delete(env, value);
        }
        arguments.push(text?);
    }
    Some(arguments)
}

unsafe fn write_error(env: *mut JNIEnv, stderr_path: jstring, message: &str) {
    let Some(path) = (unsafe { read_string(env, stderr_path) }) else {
        return;
    };
    let _ = fs::write(path, format!("error {message}\n"));
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_dev_lampas_replay_ReplayNative_execute(
    env: *mut JNIEnv,
    _class: jclass,
    arguments: jobjectArray,
    stdout_path: jstring,
    stderr_path: jstring,
) -> jint {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(mut argv) = (unsafe { read_arguments(env, arguments) }) else {
            return Err("cannot decode replay arguments".to_owned());
        };
        let stdout_path = unsafe { read_string(env, stdout_path) }
            .ok_or_else(|| "cannot decode replay stdout path".to_owned())?;
        let stderr_path = unsafe { read_string(env, stderr_path) }
            .ok_or_else(|| "cannot decode replay stderr path".to_owned())?;
        argv.insert(0, "lampas".to_owned());
        let outcome = run_embedded(&argv);
        fs::write(&stdout_path, &outcome.stdout)
            .map_err(|error| format!("cannot write replay stdout: {error}"))?;
        fs::write(&stderr_path, &outcome.stderr)
            .map_err(|error| format!("cannot write replay stderr: {error}"))?;
        Ok(outcome.code)
    }));
    match result {
        Ok(Ok(code)) => code,
        Ok(Err(message)) => {
            unsafe {
                write_error(env, stderr_path, &message);
            }
            1
        }
        Err(_) => {
            unsafe {
                write_error(env, stderr_path, "Android replay helper panicked");
            }
            1
        }
    }
}
