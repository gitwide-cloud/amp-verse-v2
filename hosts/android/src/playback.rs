//! Android media controls use the same Core routes as the foreground player.
use amp_core::Core;
use amp_engine_sdk::*;
use jni::{JNIEnv, objects::JObject};
use serde_json::{Value, json};
use std::sync::OnceLock;
use tauri::{Wry, plugin::PluginHandle};
use tokio::sync::broadcast::error::RecvError;

static DJ_SESSION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HOST: OnceLock<Core> = OnceLock::new();

pub(super) fn attached() -> bool {
    HOST.get().is_some()
}

pub(super) async fn call(core: &Core, engine: &str, method: &str, params: Value) -> Option<Value> {
    let req = Request {
        id: 0,
        engine: engine.parse().ok()?,
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    };
    match core.request(req, Origin::LocalUi).await.outcome {
        Outcome::Ok(v) => Some(v),
        _ => None,
    }
}
pub(super) async fn publish(native: &PluginHandle<Wry>, topic: &str, data: Value) {
    let _ = native
        .run_mobile_plugin_async::<bool>("mediaEvent", json!({"topic":topic,"data":data}))
        .await;
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_cloud_gitwide_ampverse_v2_AmpPlaybackService_transport(
    _env: JNIEnv,
    _service: JObject,
    command: i32,
    ms: i64,
    remote: jni::sys::jboolean,
) {
    let Some(core) = HOST.get().or_else(super::auto::existing) else {
        return;
    };
    let (engine, method, params) = match command {
        0 => ("player", "stop", json!({})),
        1 => ("player", "play", json!({})),
        2 => ("player", "pause", json!({})),
        3 => ("player", "previous", json!({})),
        4 => ("player", "next", json!({})),
        5 if ms >= 0 => ("player", "seek", json!({"seconds":ms as f64/1000.})),
        6 if remote == 0 => ("dj.ai", "skip", json!({})),
        7 if remote == 0 => ("player", "jump", json!({"seconds":-15})),
        8 if remote == 0 => ("player", "jump", json!({"seconds":30})),
        9 if remote == 0 => ("player", "network_changed", json!({})),
        _ => return,
    };
    tauri::async_runtime::spawn(async move {
        if remote != 0 {
            if watch_enabled(core).await {
                control(core, method, params).await;
            }
        } else if command <= 2 && DJ_SESSION.load(std::sync::atomic::Ordering::Acquire) {
            call(core, "dj", "media_transport", json!({"action":method})).await;
            if command != 1 {
                call(core, "player", method, json!({})).await;
            }
        } else {
            call(core, engine, method, params).await;
        }
    });
}

async fn watch_enabled(core: &Core) -> bool {
    let Some(settings) = call(core, "core", "settings.get", json!({"engine":"remote"})).await
    else {
        return false;
    };
    settings["show_server_on_watch"] != false
        && call(core, "remote", "control_status", json!({}))
            .await
            .is_some()
        && call(core, "server", "remote_status", json!({}))
            .await
            .is_some_and(|s| s["paired"] == true)
}
async fn control(core: &Core, method: &str, params: Value) -> Option<Value> {
    call(
        core,
        "server",
        "control",
        json!({"engine":"player","method":method,"params":params}),
    )
    .await
}
async fn watch(core: Core, native: PluginHandle<Wry>) {
    let mut active = false;
    let mut track = super::watch::Track::default();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(if active { 2 } else { 15 })).await;
        if watch_enabled(&core).await
            && let Some(mut state) = control(&core, "state", json!({})).await
        {
            state["position"] = control(&core, "position", json!({}))
                .await
                .unwrap_or_default();
            let settings = call(&core, "core", "settings.get", json!({"engine":"server"}))
                .await
                .unwrap_or_default();
            if let Some(query) = track.request(&settings, &state)
                && let Some(details) = call(&core, "server", "control", query).await
            {
                track.receive(&details);
            }
            track.project(&settings, &mut state);
            publish(&native, "remote.state", state).await;
            active = true;
        } else if active {
            track = super::watch::Track::default();
            publish(&native, "remote.state", json!({})).await;
            active = false;
        }
    }
}
pub fn start(core: Core, native: PluginHandle<Wry>) {
    let _ = HOST.set(core.clone());
    let mut events = core.subscribe();
    tauri::async_runtime::spawn(watch(core.clone(), native.clone()));
    tauri::async_runtime::spawn(async move {
        let mut current = Value::Null;
        let mut dj_live = false;
        let mut player = json!({"state":"stopped"});
        loop {
            let (topic, data) = match events.recv().await {
                Ok(a)
                    if a.topic == "dj.audio"
                        || (a.topic == "core.engines"
                            && a.data["id"] == "dj"
                            && a.data["state"] != "running") =>
                {
                    dj_live = a.data["playing"] == true;
                    if dj_live {
                        DJ_SESSION.store(true, std::sync::atomic::Ordering::Release);
                        (
                            "player.state".into(),
                            json!({"state":"playing","song":null}),
                        )
                    } else {
                        let mut state = player.clone();
                        if a.data["resumable"] == true {
                            state = json!({"state":"paused","song":null});
                        } else {
                            DJ_SESSION.store(false, std::sync::atomic::Ordering::Release);
                        }
                        ("player.state".into(), state)
                    }
                }
                Ok(a) if a.topic == "player.state" => {
                    player = a.data;
                    if dj_live
                        || (DJ_SESSION.load(std::sync::atomic::Ordering::Acquire)
                            && player["state"] != "playing")
                    {
                        continue;
                    }
                    DJ_SESSION.store(false, std::sync::atomic::Ordering::Release);
                    (a.topic, player.clone())
                }
                Ok(a) if a.topic == "player.position" && dj_live => continue,
                Ok(a) if matches!(a.topic.as_str(), "player.position" | "dj.ai.plan") => {
                    (a.topic, a.data)
                }
                Ok(_) => continue,
                Err(RecvError::Closed) => break,
                Err(RecvError::Lagged(_)) => {
                    if dj_live {
                        continue;
                    }
                    let Some(v) = call(&core, "player", "state", json!({})).await else {
                        continue;
                    };
                    player = v.clone();
                    ("player.state".into(), v)
                }
            };
            publish(&native, &topic, data.clone()).await;
            if topic != "player.state" {
                continue;
            }
            // set_queue announces a selected song before playback creates the service.
            // Fetch its metadata only once the session can accept it, including replays.
            if data["state"] == "stopped" {
                current = Value::Null;
                continue;
            }
            if current == data["song"] {
                continue;
            }
            current = data["song"].clone();
            if !current.is_string() || data["book"].is_object() {
                continue;
            }
            let id = current.clone();
            if id.as_str().is_some_and(|id| id.starts_with("file:")) {
                publish(
                    &native,
                    "metadata",
                    json!({"song":id,"title":data["title"],"artist":data["artist"]}),
                )
                .await;
                continue;
            }
            let native = native.clone();
            let core = core.clone();
            tauri::async_runtime::spawn(async move {
                let Some(song) = call(&core, "library", "song", json!({"id":id})).await else {
                    return;
                };
                publish(&native,"metadata",json!({"song":id,"title":song["title"],"artist":song["tags"]["artist"],"album":song["tags"]["album"]})).await;
                if let Some(art) =
                    call(&core, "library", "artwork", json!({"id":id,"size":256})).await
                {
                    publish(&native, "artwork", json!({"song":id,"art":art})).await;
                }
            });
        }
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_cloud_gitwide_ampverse_v2_UpdatesPlugin_outputsChanged(
    _env: JNIEnv,
    _plugin: JObject,
) {
    if let Some(core) = HOST.get() {
        tauri::async_runtime::spawn(async move {
            call(core, "player", "refresh_outputs", json!({})).await;
        });
    }
}
