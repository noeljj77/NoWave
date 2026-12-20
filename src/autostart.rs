//! Start with Windows: a value under HKCU\...\Run that launches NoWave hidden in the tray.

use std::ptr::null_mut;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

/// Command-line flag that starts NoWave in the tray instead of showing the window.
pub const HIDDEN_FLAG: &str = "--hidden";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "NoWave";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// True when the Run entry exists.
pub fn enabled() -> bool {
    let (key, value) = (wide(RUN_KEY), wide(VALUE));
    let mut size = 0u32;
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), &mut size)
    };
    status == 0
}

/// Adds the Run entry for this executable, or removes it.
pub fn set(on: bool) -> Result<(), String> {
    let (key, value) = (wide(RUN_KEY), wide(VALUE));
    let status = if on {
        let exe = std::env::current_exe().map_err(|e| format!("Couldn't find NoWave's own path: {e}"))?;
        let command = wide(&format!("\"{}\" {HIDDEN_FLAG}", exe.display()));
        let bytes = (command.len() * 2) as u32;
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), REG_SZ, command.as_ptr().cast(), bytes) }
    } else {
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
        // Already gone counts as done (ERROR_FILE_NOT_FOUND).
        if status == 2 { 0 } else { status }
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("Couldn't change Start with Windows (error {status})."))
    }
}
