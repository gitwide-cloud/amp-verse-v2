//! Taskbar thumbnail buttons on Windows (issue 360): previous, play/pause and next under the
//! taskbar preview. A click is sent to the main window as the `amp-thumb` event, which plays it
//! through the Player like the player bar does.
use std::sync::OnceLock;
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::CreateBitmap;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{
    DefSubclassProc, ITaskbarList3, SetWindowSubclass, THB_FLAGS, THB_ICON, THB_TOOLTIP,
    THBF_ENABLED, THUMBBUTTON, TaskbarList,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, HICON, ICONINFO, RegisterWindowMessageW, WM_COMMAND,
};
use windows::core::w;

const PREV: u32 = 1;
const TOGGLE: u32 = 2;
const NEXT: u32 = 3;
const THBN_CLICKED: u32 = 0x1800;
static APP: OnceLock<AppHandle> = OnceLock::new();
static CREATED: OnceLock<u32> = OnceLock::new();

/// A 16×16 white glyph as an icon. `on(x, y)` says which pixels are lit.
fn icon(on: impl Fn(i32, i32) -> bool) -> Option<HICON> {
    let mut color = vec![0u8; 16 * 16 * 4];
    for y in 0..16 {
        for x in 0..16 {
            if on(x, y) {
                let i = ((y * 16 + x) * 4) as usize;
                color[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    let mask = [0u8; 16 * 16 / 8];
    unsafe {
        let hbm_color = CreateBitmap(16, 16, 1, 32, Some(color.as_ptr().cast()));
        let hbm_mask = CreateBitmap(16, 16, 1, 1, Some(mask.as_ptr().cast()));
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        CreateIconIndirect(&info).ok()
    }
}
/// Right-pointing triangle with its flat side at x0, 8 wide.
fn tri_right(x: i32, y: i32, x0: i32) -> bool {
    x >= x0 && x < x0 + 8 && (y - 8).abs() * 8 <= (x0 + 8 - x) * 6
}
/// Left-pointing triangle with its flat side at x1, 8 wide.
fn tri_left(x: i32, y: i32, x1: i32) -> bool {
    x <= x1 && x > x1 - 8 && (y - 8).abs() * 8 <= (x - (x1 - 8)) * 6
}
fn glyph(id: u32, playing: bool) -> Option<HICON> {
    match id {
        PREV => icon(|x, y| ((2..=3).contains(&x) && (3..=13).contains(&y)) || tri_left(x, y, 12)),
        NEXT => {
            icon(|x, y| ((12..=13).contains(&x) && (3..=13).contains(&y)) || tri_right(x, y, 3))
        }
        _ if playing => icon(|x, y| {
            (3..=12).contains(&y) && (((4..=6).contains(&x)) || ((9..=11).contains(&x)))
        }),
        _ => icon(|x, y| tri_right(x, y, 4)),
    }
}
fn button(id: u32, playing: bool) -> THUMBBUTTON {
    let tip = match id {
        PREV => "Previous",
        NEXT => "Next",
        _ if playing => "Pause",
        _ => "Play",
    };
    let mut sz = [0u16; 260];
    for (i, c) in tip.encode_utf16().enumerate() {
        sz[i] = c;
    }
    THUMBBUTTON {
        dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
        iId: id,
        iBitmap: 0,
        hIcon: glyph(id, playing).unwrap_or_default(),
        szTip: sz,
        dwFlags: THBF_ENABLED,
    }
}
fn taskbar() -> Option<ITaskbarList3> {
    unsafe {
        let list: ITaskbarList3 =
            CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok()?;
        list.HrInit().ok()?;
        Some(list)
    }
}
fn add(hwnd: HWND, playing: bool) {
    if let Some(list) = taskbar() {
        let buttons = [
            button(PREV, playing),
            button(TOGGLE, playing),
            button(NEXT, playing),
        ];
        unsafe {
            if list.ThumbBarAddButtons(hwnd, &buttons).is_err() {
                let _ = list.ThumbBarUpdateButtons(hwnd, &buttons);
            }
        }
    }
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if Some(&msg) == CREATED.get() {
        add(hwnd, false);
    } else if msg == WM_COMMAND && ((wparam.0 >> 16) & 0xffff) as u32 == THBN_CLICKED {
        let action = match (wparam.0 & 0xffff) as u32 {
            PREV => "previous",
            NEXT => "next",
            _ => "toggle",
        };
        if let Some(app) = APP.get() {
            let _ = app.emit_to("main", "amp-thumb", action);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn main_hwnd(app: &AppHandle) -> Option<HWND> {
    Some(HWND(app.get_webview_window("main")?.hwnd().ok()?.0 as _))
}

/// Hooks the main window: buttons appear once Windows has made its taskbar button.
pub(crate) fn install(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let _ = CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) });
    if let Some(hwnd) = main_hwnd(app) {
        unsafe {
            let _ = SetWindowSubclass(hwnd, Some(proc), 1, 0);
        }
        add(hwnd, false);
    }
}

/// Switches the middle button between play and pause.
#[tauri::command]
pub(crate) fn set_thumb_playing(app: AppHandle, playing: bool) -> Result<(), String> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if let (Some(hwnd), Some(list)) = (main_hwnd(&handle), taskbar()) {
            let buttons = [
                button(PREV, playing),
                button(TOGGLE, playing),
                button(NEXT, playing),
            ];
            unsafe {
                let _ = list.ThumbBarUpdateButtons(hwnd, &buttons);
            }
        }
    })
    .map_err(|e| e.to_string())
}
