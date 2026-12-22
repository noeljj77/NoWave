//! Start with Windows: a value under HKCU\...\Run that launches NoWave hidden in the tray.

use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
};

/// Command-line flag that starts NoWave in the tray instead of showing the window.
pub const HIDDEN_FLAG: &str = "--hidden";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "NoWave";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The command that starts this executable in the tray.
fn command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Couldn't find NoWave's own path: {e}"))?;
    Ok(format!("\"{}\" {HIDDEN_FLAG}", exe.display()))
}

/// True when the Run entry starts this executable. An entry for another copy, such as one that
/// has since moved, counts as off, so turning it on repairs it.
pub fn enabled() -> bool {
    let entry = crate::soloist::process::user_registry(RUN_KEY, VALUE);
    entry.is_some_and(|e| command().is_ok_and(|c| c.eq_ignore_ascii_case(&e)))
}

/// Adds the Run entry for this executable, or removes it.
pub fn set(on: bool) -> Result<(), String> {
    let (key, value) = (wide(RUN_KEY), wide(VALUE));
    let status = if on {
        let command = wide(&command()?);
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
