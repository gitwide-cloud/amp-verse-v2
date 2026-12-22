#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod taskbar;
#[cfg(all(windows, target_arch = "x86_64"))]
mod updates;

include!("../../tauri_bridge.rs");

fn main() {
    run()
}
