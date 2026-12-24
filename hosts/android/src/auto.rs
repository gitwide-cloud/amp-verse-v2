//! Android Auto can bind before Tauri starts. Both entry points share one Core.
use amp_core::Core;
use jni::{
    JNIEnv,
    objects::{JClass, JObject, JString, JValue},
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
        "library" => matches!(
            method,
            "auto_page" | "cached_catalog" | "song" | "artwork" | "songs"
        ),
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
        "server" => matches!(method, "remote_status" | "auto_catalog"),
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_cloud_gitwide_ampverse_v2_AmpAutoCore_attachVault(
    env: JNIEnv,
    instance: JObject,
) {
    let (Ok(vm), Ok(service)) = (env.get_java_vm(), env.new_global_ref(instance)) else {
        return;
    };
    amp_common::register_auto_vault(move |args| {
        let mut env = vm.attach_current_thread().ok()?;
        let device = env.new_string(args["device"].as_str()?).ok()?;
        let value = env
            .call_method(
                service.as_obj(),
                "readPairing",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(device.as_ref())],
            )
            .ok()?
            .l()
            .ok()?;
        if value.is_null() {
            return None;
        }
        let value = JString::from(value);
        let result: String = env.get_string(&value).ok()?.into();
        Some(result)
    });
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
