//! Notification-area icon, global media keys and close-to-tray, on a thread with its own
//! hidden window and message loop so they keep working while NoWave's window is hidden.

use crate::smtc;
use crate::soloist::model::Control;
use crate::soloist::{Cmd, PLAYING};
use std::ptr::null;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use tokio::sync::mpsc::UnboundedSender;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, RegisterHotKey, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Set when the user picks Quit, so the next close request really exits.
pub static QUITTING: AtomicBool = AtomicBool::new(false);
/// True once the tray icon exists; without it, closing the window quits.
pub static READY: AtomicBool = AtomicBool::new(false);

static CMD: OnceLock<UnboundedSender<Cmd>> = OnceLock::new();
static TRAY_HWND: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

const WM_TRAY: u32 = WM_APP + 1;
const ID_SHOW: usize = 1;
pub const ID_PLAY: usize = 2;
pub const ID_NEXT: usize = 3;
pub const ID_PREV: usize = 4;
const ID_QUIT: usize = 5;
const HOTKEYS: [(i32, u16); 3] = [
    (ID_PLAY as i32, VK_MEDIA_PLAY_PAUSE),
    (ID_NEXT as i32, VK_MEDIA_NEXT_TRACK),
    (ID_PREV as i32, VK_MEDIA_PREV_TRACK),
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn spawn(cmd: UnboundedSender<Cmd>) {
    let _ = CMD.set(cmd);
    let spawned = std::thread::Builder::new().name("tray".into()).spawn(|| unsafe { run() });
    if let Err(e) = spawned {
        tracing::warn!(%e, "tray thread failed to start");
    }
}

/// If NoWave is already running, brings its window up and returns true.
pub fn activate_existing() -> bool {
    let class = wide("NoWaveTray");
    let h = unsafe { FindWindowW(class.as_ptr(), null()) };
    if h.is_null() {
        return false;
    }
    // Same message as a left click on its tray icon; let it take the foreground.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    unsafe { PostMessageW(h, WM_TRAY, 0, WM_LBUTTONUP as LPARAM) };
    true
}

/// Removes the tray icon and ends its thread.
pub fn shutdown() {
    let hwnd = TRAY_HWND.load(Ordering::Acquire);
    if !hwnd.is_null() {
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
}

/// Hides NoWave's main window (it stays in the tray).
pub fn hide_main() {
    if let Some(h) = main_window() {
        unsafe { ShowWindow(h, SW_HIDE) };
    }
}

fn show_main() {
    if let Some(h) = main_window() {
        unsafe {
            ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(h);
        }
    }
}

/// NoWave's eframe window: the top-level window of this process titled "NoWave".
pub fn main_window() -> Option<HWND> {
    let title = wide("NoWave");
    let mut h: HWND = std::ptr::null_mut();
    loop {
        h = unsafe { FindWindowExW(std::ptr::null_mut(), h, null(), title.as_ptr()) };
        if h.is_null() {
            return None;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, &mut pid) };
        if pid == unsafe { GetCurrentProcessId() } {
            return Some(h);
        }
    }
}

fn control(c: Control) {
    if let Some(cmd) = CMD.get() {
        let _ = cmd.send(Cmd::Control(c));
    }
}

pub fn play() {
    control(Control::Play);
}

pub fn pause() {
    control(Control::Pause);
}

fn play_pause() {
    if PLAYING.load(Ordering::Relaxed) { pause() } else { play() }
}

unsafe fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid
}

unsafe fn add_icon(hwnd: HWND) -> bool {
    let mut nid = unsafe { icon_data(hwnd) };
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    // Resource 1 is the app icon (assets/nowave.rc).
    nid.hIcon = unsafe { LoadIconW(GetModuleHandleW(null()), std::ptr::without_provenance(1)) };
    let tip = wide("NoWave");
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 }
}

unsafe fn run() {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let class = wide("NoWaveTray");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let title = wide("NoWave tray");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            tracing::warn!("tray window could not be created");
            return;
        }
        TRAY_HWND.store(hwnd, Ordering::Release);
        TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::Relaxed);
        READY.store(add_icon(hwnd), Ordering::Release);
        smtc::attach(hwnd);
        SetTimer(hwnd, 1, smtc::TICK_MS, None);
        for (id, vk) in HOTKEYS {
            if RegisterHotKey(hwnd, id, MOD_NOREPEAT, vk as u32) == 0 {
                tracing::warn!(vk, "media key is taken by another app");
            }
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn menu(hwnd: HWND) {
    unsafe {
        let m = CreatePopupMenu();
        let play = if PLAYING.load(Ordering::Relaxed) { "Pause" } else { "Play" };
        for (id, text) in [
            (ID_SHOW, "Show NoWave"),
            (0, ""),
            (ID_PLAY, play),
            (ID_NEXT, "Next"),
            (ID_PREV, "Previous"),
            (0, ""),
            (ID_QUIT, "Quit"),
        ] {
            if id == 0 {
                AppendMenuW(m, MF_SEPARATOR, 0, null());
            } else {
                AppendMenuW(m, MF_STRING, id, wide(text).as_ptr());
            }
        }
        SetMenuDefaultItem(m, ID_SHOW as u32, 0);
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // Required so the menu closes when the user clicks elsewhere.
        SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(m);
        command(chosen as usize);
    }
}

/// Runs a tray menu, media key or taskbar button command.
pub fn command(id: usize) {
    match id {
        ID_SHOW => show_main(),
        ID_PLAY => play_pause(),
        ID_NEXT => control(Control::Next),
        ID_PREV => control(Control::Previous),
        ID_QUIT => {
            QUITTING.store(true, Ordering::Release);
            // A hidden eframe window doesn't run frames, so show it before asking it to close.
            show_main();
            if let Some(h) = main_window() {
                unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_HOTKEY => command(wp),
            WM_TIMER => smtc::tick(),
            WM_TRAY => match lp as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show_main(),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(hwnd),
                _ => {}
            },
            WM_CLOSE => {
                let nid = icon_data(hwnd);
                Shell_NotifyIconW(NIM_DELETE, &nid);
                DestroyWindow(hwnd);
            }
            WM_DESTROY => PostQuitMessage(0),
            // Explorer restarted: the icon must be added again.
            m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
                READY.store(add_icon(hwnd), Ordering::Release);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}
