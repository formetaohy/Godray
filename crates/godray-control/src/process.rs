#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if result == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(unix)]
pub fn terminate(pid: u32, force: bool) -> Result<(), String> {
    if !alive(pid) {
        return Ok(());
    }
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    let result = unsafe { libc::kill(pid as libc::pid_t, signal) };
    if result == 0 {
        Ok(())
    } else {
        Err(format!(
            "cannot terminate process {pid}: {}",
            std::io::Error::last_os_error()
        ))
    }
}

#[cfg(unix)]
pub fn terminate_tree(pid: u32, _started: u64, force: bool) -> Result<(), String> {
    if pid == 0 {
        return Ok(());
    }
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    let group = unsafe { libc::kill(-(pid as libc::pid_t), signal) };
    if group == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return terminate(pid, force);
    }
    Err(format!("cannot terminate process group {pid}: {error}"))
}

#[cfg(windows)]
const STILL_ACTIVE: u32 = 259;

#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return false;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return false;
    }
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    unsafe {
        CloseHandle(handle);
    }
    ok != 0 && code == STILL_ACTIVE
}

#[cfg(windows)]
pub fn start_time(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut creation = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exit = creation;
    let mut kernel = creation;
    let mut user = creation;
    let ok = unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
    unsafe {
        CloseHandle(handle);
    }
    (ok != 0)
        .then(|| (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
}

#[cfg(target_os = "linux")]
pub fn start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let close = stat.rfind(')')?;
    let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
    fields.get(19)?.parse().ok()
}

#[cfg(all(unix, not(target_os = "linux")))]
pub fn start_time(_pid: u32) -> Option<u64> {
    None
}

#[cfg(not(any(unix, windows)))]
pub fn start_time(_pid: u32) -> Option<u64> {
    None
}

#[cfg(windows)]
pub fn terminate(pid: u32, _force: bool) -> Result<(), String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    if !alive(pid) {
        return Ok(());
    }
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle.is_null() {
        return Err(format!("cannot open process {pid} for termination"));
    }
    let ok = unsafe { TerminateProcess(handle, 1) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 {
        Err(format!("cannot terminate process {pid}"))
    } else {
        Ok(())
    }
}

#[cfg(windows)]
pub fn terminate_tree(pid: u32, started: u64, force: bool) -> Result<(), String> {
    if pid == 0 {
        return Ok(());
    }
    let current = std::process::id();
    if pid == current {
        return Err(format!("cannot terminate the current process {pid}"));
    }
    let root_started = (started != 0).then_some(started);
    let root_matches =
        alive(pid) && root_started.is_none_or(|started| start_time(pid) == Some(started));
    let mut last_error = None;
    if root_matches && let Err(error) = terminate(pid, force) {
        last_error = Some(error);
    }
    for _ in 0..256 {
        let descendants = descendants(pid, root_started, current);
        if descendants.is_empty() {
            if !root_matches || !alive(pid) {
                return Ok(());
            }
            if let Err(error) = terminate(pid, force) {
                last_error = Some(error);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        for child in &descendants {
            if let Err(error) = terminate(*child, force) {
                last_error = Some(error);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let remaining = descendants(pid, root_started, current);
    if remaining.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "cannot terminate child processes of process {pid}: {remaining:?}{}",
            last_error.map_or_else(String::new, |error| format!(": {error}"))
        ))
    }
}

#[cfg(windows)]
fn descendants(root: u32, root_started: Option<u64>, current: u32) -> Vec<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let mut entries = Vec::new();
    let mut entry = unsafe { std::mem::zeroed::<PROCESSENTRY32W>() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut okay = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while okay {
        entries.push((entry.th32ProcessID, entry.th32ParentProcessID));
        okay = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    unsafe {
        CloseHandle(snapshot);
    }
    let mut found = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for &(pid, parent_pid) in &entries {
            if parent_pid != parent || pid == 0 || pid == parent || pid == current {
                continue;
            }
            if found.contains(&pid) {
                continue;
            }
            if let Some(started) = root_started
                && start_time(pid).is_some_and(|child_started| child_started < started)
            {
                continue;
            }
            found.push(pid);
            frontier.push(pid);
        }
    }
    found
}

#[cfg(not(any(unix, windows)))]
pub fn alive(pid: u32) -> bool {
    pid != 0
}

#[cfg(not(any(unix, windows)))]
pub fn terminate(_pid: u32, _force: bool) -> Result<(), String> {
    Err("process termination is unsupported on this platform".to_owned())
}

#[cfg(not(any(unix, windows)))]
pub fn terminate_tree(pid: u32, _started: u64, force: bool) -> Result<(), String> {
    terminate(pid, force)
}
