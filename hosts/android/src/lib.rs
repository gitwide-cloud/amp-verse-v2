#![cfg(target_os = "android")]

#[cfg(not(any(feature = "lite", feature = "full")))]
compile_error!("Select the lite or full Android feature.");

include!("../../tauri_bridge.rs");

mod auto;
mod mobile;
mod playback;
mod watch;

mod services;
