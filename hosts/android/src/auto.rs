//! Android Auto can bind before Tauri starts. Both entry points share one Core.
use amp_core::Core;
use jni::{
    JNIEnv,
    objects::{JClass, JString},
};
use serde_json::{Value, json};
use std::{io, path::PathBuf};
use tokio::sync::OnceCell;

static CORE: OnceCell<Core> = OnceCell::const_new();

pub fn existing() -> Option<&'static Core> {
    CORE.get()
}

pub async fn shared(profile: PathBuf) -> io::Result<Core> {
    CORE.get_or_try_init(|| amp_common::start_at(amp_common::Host::Desktop, profile))
        .await
        .cloned()
}

fn allowed(engine: &str, method: &str, p: &Value) -> bool {
    match engine {
        "core" => method == "settings.get" && p["engine"] == "auto" || method == "manifest",
        "library" => matches!(method, "auto_page" | "song" | "artwork" | "songs"),
        "player" => matches!(
            method,
            "state"
                | "position"
                | "queue"
                | "set_queue"
                | "play"
                | "pause"
                | "stop"
                | "previous"
                | "next"
                | "seek"
                | "jump"
                | "set_speed"
                | "set_repeat"
                | "set_shuffle"
        ),
        "playlists" => matches!(method, "list" | "play"),
        "bookshelf" => matches!(method, "list" | "play" | "get"),
        "podcasts" => matches!(method, "list" | "episodes" | "play"),
        "dj.ai" => matches!(method, "start" | "skip" | "plan"),
        "server" => method == "remote_status",
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_cloud_gitwide_ampverse_v2_AmpAutoCore_query(
    mut env: JNIEnv,
    _class: JClass,
    profile: JString,
    request: JString,
) -> jni::sys::jstring {
    let mut query = || -> Option<jni::sys::jstring> {
        let profile: String = env.get_string(&profile).ok()?.into();
        let text: String = env.get_string(&request).ok()?.into();
        let req: Value = serde_json::from_str(&text).ok()?;
        let engine = req["engine"].as_str()?;
        let method = req["method"].as_str()?;
        let p = &req["params"];
        if !allowed(engine, method, p) {
            return None;
        }
        let reply = tauri::async_runtime::block_on(async {
            let core = shared(profile.into()).await.ok()?;
            super::playback::call(&core, engine, method, p.clone()).await
        })?;
        let out = json!({"result":reply,"attached":super::playback::attached()});
        Some(env.new_string(out.to_string()).ok()?.into_raw())
    };
    query().unwrap_or(std::ptr::null_mut())
}
