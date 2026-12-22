#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(windows, target_arch = "x86_64"))]
mod updates;
mod taskbar;

include!("../../tauri_bridge.rs");

fn main() {
    run()
}
