//! Win32 helpers for the Soloist child process.

use std::mem::{size_of, zeroed};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, CTRL_C_EVENT, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Reads a user environment variable, falling back to HKCU\Environment so a value set
/// after the launching shell started is still found.
pub fn user_env(name: &str) -> Option<String> {
    let set = |v: &String| !v.trim().is_empty();
    std::env::var(name).ok().filter(set).or_else(|| user_registry("Environment", name).filter(set))
}

/// A string value under HKEY_CURRENT_USER.
pub fn user_registry(key: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, value) = (wide(key), wide(value));
    unsafe {
        let mut bytes = 0u32;
        let get = |buf: *mut std::ffi::c_void, bytes: &mut u32| {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf,
                bytes,
            )
        };
        if get(std::ptr::null_mut(), &mut bytes) != 0 || bytes < 2 {
            return None;
        }
        let mut buf = vec![0u16; bytes as usize / 2];
        if get(buf.as_mut_ptr().cast(), &mut bytes) != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// PIDs of every running soloist.exe.
pub fn find_running() -> Vec<u32> {
    let mut pids = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return pids;
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut entry) != 0;
        while ok {
            let name = &entry.szExeFile;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            if String::from_utf16_lossy(&name[..len]).eq_ignore_ascii_case("soloist.exe") {
                pids.push(entry.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
    }
    pids
}

/// Puts the child in a job that is killed when NoWave exits, so a crash never orphans Soloist.
pub fn tie_to_app(process: HANDLE) {
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if !job.is_null() {
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
        }
        job as usize
    });
    if job != 0 {
        unsafe { AssignProcessToJobObject(job as HANDLE, process) };
    }
}

/// Sends Ctrl+C to a console process so it can shut down cleanly.
/// Soloist has no shutdown command; this is the Windows equivalent of SIGINT.
/// NoWave ignores Ctrl+C until `restore_ctrl_c`: the event also reaches us, asynchronously.
pub fn send_ctrl_c(pid: u32) -> bool {
    unsafe {
        FreeConsole();
        if AttachConsole(pid) == 0 {
            reattach_parent_console();
            return false;
        }
        SetConsoleCtrlHandler(None, 1);
        let sent = GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) != 0;
        FreeConsole();
        reattach_parent_console();
        sent
    }
}

/// Call once the target has exited, so the event has certainly been delivered.
pub fn restore_ctrl_c() {
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

fn reattach_parent_console() {
    // Debug builds run in a terminal; give logging its console back.
    if cfg!(debug_assertions) {
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}
