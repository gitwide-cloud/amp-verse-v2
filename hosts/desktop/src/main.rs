#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop_host;
mod player_windows;
mod taskbar;
#[cfg(windows)]
mod thumbbar;
/// Taskbar thumbnail buttons exist only on Windows; elsewhere the command does nothing.
#[cfg(not(windows))]
mod thumbbar {
    #[tauri::command]
    pub(crate) fn set_thumb_playing(_playing: bool) {}
}
#[cfg(all(windows, target_arch = "x86_64"))]
mod updates;

include!("../../tauri_bridge.rs");

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--setup")) {
        if tokio::runtime::Runtime::new()
            .and_then(|runtime| runtime.block_on(amp_common::setup::run(amp_common::Host::Desktop)))
            .is_err()
        {
            std::process::exit(1);
        }
        return;
    }
    run()
}
