//! Previous, play/pause and next buttons in the window's taskbar thumbnail (ITaskbarList3).
//! Everything here runs on the UI thread, which owns the window.

use crate::tray;
use core::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows_sys::Win32::UI::Shell::{
    THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_DISABLED, THBF_ENABLED, THBN_CLICKED, THUMBBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateIconIndirect, GWLP_WNDPROC, GetSystemMetrics, HICON, ICONINFO, RegisterWindowMessageW,
    SM_CXSMICON, SetWindowLongPtrW, WM_COMMAND, WNDPROC,
};
use windows_sys::core::GUID;

const CLSID_TASKBAR_LIST: GUID = GUID::from_u128(0x56fdf344_fd6d_11d0_958a_006097c9a090);
const IID_TASKBAR_LIST3: GUID = GUID::from_u128(0xea1afb91_9e28_4b86_90e9_9e9f8a5eefaf);

/// The slots of ITaskbarList3 used here; the others are placeholders to keep the layout.
#[repr(C)]
struct Vtbl {
    _iunknown: [usize; 3],
    hr_init: unsafe extern "system" fn(*mut c_void) -> i32,
    _list: [usize; 4],
    _list2: usize,
    _list3: [usize; 6],
    thumb_bar_add_buttons: unsafe extern "system" fn(*mut c_void, HWND, u32, *const THUMBBUTTON) -> i32,
    thumb_bar_update_buttons: unsafe extern "system" fn(*mut c_void, HWND, u32, *const THUMBBUTTON) -> i32,
}

struct State {
    list: usize,
    hwnd: usize,
    icons: [usize; 4],
    added: bool,
    shown: Option<(bool, bool)>,
}

static STATE: Mutex<State> = Mutex::new(State { list: 0, hwnd: 0, icons: [0; 4], added: false, shown: None });
static OLD_PROC: AtomicIsize = AtomicIsize::new(0);
static BUTTON_CREATED: AtomicU32 = AtomicU32::new(0);

/// Shows the buttons once the window exists and keeps play/pause and enabled state current.
/// Called every frame; does work only when something changed.
pub fn update(playing: bool, enabled: bool) {
    let Ok(mut st) = STATE.lock() else { return };
    if st.list == 0 {
        let Some(hwnd) = tray::main_window() else { return };
        if !unsafe { init(&mut st, hwnd) } {
            st.list = usize::MAX; // don't retry a failed setup every frame
        }
    }
    if st.list == usize::MAX {
        return;
    }
    if !st.added {
        st.added = unsafe { apply(&st, playing, enabled, true) };
        if st.added {
            st.shown = Some((playing, enabled));
        }
    } else if st.shown != Some((playing, enabled)) && unsafe { apply(&st, playing, enabled, false) } {
        st.shown = Some((playing, enabled));
    }
}

unsafe fn init(st: &mut State, hwnd: HWND) -> bool {
    unsafe {
        // winit has already initialised COM on this thread; this is a no-op then.
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let mut list: *mut c_void = null_mut();
        if CoCreateInstance(&CLSID_TASKBAR_LIST, null_mut(), CLSCTX_INPROC_SERVER, &IID_TASKBAR_LIST3, &mut list) != 0
            || list.is_null()
        {
            tracing::warn!("taskbar buttons unavailable");
            return false;
        }
        ((*vtbl(list)).hr_init)(list);
        st.list = list as usize;
        st.hwnd = hwnd as usize;
        let size = GetSystemMetrics(SM_CXSMICON).max(16);
        st.icons = [Glyph::Previous, Glyph::Play, Glyph::Pause, Glyph::Next].map(|g| make_icon(g, size) as usize);
        BUTTON_CREATED.store(RegisterWindowMessageW(wide("TaskbarButtonCreated").as_ptr()), Ordering::Relaxed);
        let old = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wndproc as *const () as isize);
        OLD_PROC.store(old, Ordering::Release);
        true
    }
}

unsafe fn vtbl(list: *mut c_void) -> *const Vtbl {
    unsafe { *(list as *const *const Vtbl) }
}

/// Adds the buttons (`add`) or updates them. False if the taskbar isn't ready yet.
unsafe fn apply(st: &State, playing: bool, enabled: bool, add: bool) -> bool {
    let flags = if enabled { THBF_ENABLED } else { THBF_DISABLED };
    let button = |id: usize, icon: usize, tip: &str| {
        let mut b: THUMBBUTTON = unsafe { std::mem::zeroed() };
        b.dwMask = THB_ICON | THB_TOOLTIP | THB_FLAGS;
        b.iId = id as u32;
        b.hIcon = icon as HICON;
        b.dwFlags = flags;
        let tip = wide(tip);
        let n = tip.len().min(b.szTip.len());
        b.szTip[..n].copy_from_slice(&tip[..n]);
        b
    };
    let (play_icon, play_tip) = if playing { (st.icons[2], "Pause") } else { (st.icons[1], "Play") };
    let buttons = [
        button(tray::ID_PREV, st.icons[0], "Previous"),
        button(tray::ID_PLAY, play_icon, play_tip),
        button(tray::ID_NEXT, st.icons[3], "Next"),
    ];
    let list = st.list as *mut c_void;
    let hwnd = st.hwnd as HWND;
    unsafe {
        let v = vtbl(list);
        let hr = if add {
            ((*v).thumb_bar_add_buttons)(list, hwnd, 3, buttons.as_ptr())
        } else {
            ((*v).thumb_bar_update_buttons)(list, hwnd, 3, buttons.as_ptr())
        };
        hr >= 0
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_COMMAND && (wp >> 16) as u32 == THBN_CLICKED {
        tray::command(wp & 0xFFFF);
        return 0;
    }
    if msg != 0 && msg == BUTTON_CREATED.load(Ordering::Relaxed) {
        // The taskbar (re)created our button, e.g. after Explorer restarted: add them again.
        if let Ok(mut st) = STATE.try_lock() {
            st.added = false;
            st.shown = None;
        }
    }
    let old: WNDPROC = unsafe { std::mem::transmute(OLD_PROC.load(Ordering::Acquire)) };
    unsafe { CallWindowProcW(old, hwnd, msg, wp, lp) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

#[derive(Clone, Copy)]
enum Glyph {
    Previous,
    Play,
    Pause,
    Next,
}

/// Shape coverage at (x, y) in a unit square.
fn inside(g: Glyph, x: f32, y: f32) -> bool {
    let tri = |(ax, ay): (f32, f32), (bx, by): (f32, f32), (cx, cy): (f32, f32)| {
        let s = |px: f32, py: f32, qx: f32, qy: f32| (x - qx) * (py - qy) - (px - qx) * (y - qy);
        let (d1, d2, d3) = (s(ax, ay, bx, by), s(bx, by, cx, cy), s(cx, cy, ax, ay));
        !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
    };
    let rect = |x0: f32, x1: f32| (x0..=x1).contains(&x) && (0.22..=0.78).contains(&y);
    match g {
        Glyph::Play => tri((0.3, 0.18), (0.3, 0.82), (0.8, 0.5)),
        Glyph::Pause => rect(0.27, 0.42) || rect(0.58, 0.73),
        Glyph::Next => tri((0.22, 0.22), (0.22, 0.78), (0.62, 0.5)) || rect(0.64, 0.76),
        Glyph::Previous => tri((0.78, 0.22), (0.78, 0.78), (0.38, 0.5)) || rect(0.24, 0.36),
    }
}

/// Alpha for each pixel, 4x4 supersampled.
fn coverage(g: Glyph, size: i32) -> Vec<u8> {
    let n = size as usize;
    let mut out = vec![0u8; n * n];
    for py in 0..n {
        for px in 0..n {
            let mut hits = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (px as f32 + (sx as f32 + 0.5) / 4.0) / n as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / 4.0) / n as f32;
                    hits += inside(g, x, y) as u32;
                }
            }
            out[py * n + px] = (hits * 255 / 16) as u8;
        }
    }
    out
}

/// A white icon with smooth edges.
unsafe fn make_icon(g: Glyph, size: i32) -> HICON {
    unsafe {
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut c_void = null_mut();
        let color = CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if color.is_null() || bits.is_null() {
            return null_mut();
        }
        let alpha = coverage(g, size);
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, alpha.len());
        for (p, a) in px.iter_mut().zip(alpha) {
            *p = (a as u32) << 24 | 0x00FF_FFFF;
        }
        let mask = CreateBitmap(size, size, 1, 1, null());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_have_ink_and_clear_edges() {
        for g in [Glyph::Previous, Glyph::Play, Glyph::Pause, Glyph::Next] {
            let c = coverage(g, 16);
            assert!(c.iter().filter(|&&a| a > 128).count() > 30);
            assert_eq!(c[0], 0); // corner stays transparent
            assert_eq!(c[16 * 16 - 1], 0);
        }
    }
}
