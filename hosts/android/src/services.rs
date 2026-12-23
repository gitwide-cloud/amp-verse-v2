use amp_core::{AddonAccess, Core};
use amp_engine_sdk::*;
use jni::{
    JNIEnv,
    objects::{JByteArray, JObject, JString},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tauri::{Wry, plugin::PluginHandle};

const LIMIT: usize = 512 * 1024;
static HOST: OnceLock<Core> = OnceLock::new();
static EVENTS: Mutex<BTreeMap<EngineId, Ctx>> = Mutex::new(BTreeMap::new());

#[unsafe(no_mangle)]
pub extern "system" fn Java_cloud_gitwide_ampverse_v2_UpdatesPlugin_route(
    mut env: JNIEnv,
    _plugin: JObject,
    name: JString,
    input: JByteArray,
) -> jni::sys::jbyteArray {
    let mut route = || -> Option<jni::sys::jbyteArray> {
        let name: String = env.get_string(&name).ok()?.into();
        let id: EngineId = name.parse().ok()?;
        let bytes = env.convert_byte_array(input).ok()?;
        if bytes.len() > LIMIT {
            return None;
        }
        match serde_json::from_slice(&bytes).ok()? {
            Envelope::Request(r) => {
                let reply =
                    tauri::async_runtime::block_on(HOST.get()?.request(r, Origin::Addon { id }));
                let data = serde_json::to_vec(&Envelope::Reply(reply)).ok()?;
                if data.len() > LIMIT {
                    return None;
                }
                Some(env.byte_array_from_slice(&data).ok()?.into_raw())
            }
            Envelope::Announcement(a)
                if a.engine == id || (name == "dj" && a.engine.as_str() == "dj.ai") =>
            {
                let ctx = EVENTS.lock().ok()?.get(&a.engine)?.clone();
                ctx.announce(&a.topic, a.data);
                None
            }
            _ => None,
        }
    };
    route().unwrap_or(std::ptr::null_mut())
}

struct Proxy {
    manifest: Manifest,
    owner: EngineId,
    native: PluginHandle<Wry>,
}
#[async_trait::async_trait]
impl Engine for Proxy {
    fn manifest(&self) -> Manifest {
        self.manifest.clone()
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        EVENTS.lock().unwrap().insert(self.manifest.id.clone(), ctx);
        Ok(())
    }
    async fn stop(&mut self) {
        EVENTS.lock().unwrap().remove(&self.manifest.id);
    }
    async fn handle(&mut self, r: Request, _: &Ctx) -> Outcome {
        let id = r.id;
        let Ok(data) = serde_json::to_string(&Envelope::Request(r)) else {
            return Outcome::error(ErrorCode::BadParams, "Invalid Android request.");
        };
        if data.len() > LIMIT {
            return Outcome::error(ErrorCode::BadParams, "too_large");
        }
        let result = self
            .native
            .run_mobile_plugin_async::<String>("callAddon", json!({"id":self.owner,"data":data}))
            .await;
        match result {
            Ok(s) if s.len() <= LIMIT => {
                if let Ok(Envelope::Reply(reply)) = serde_json::from_str(&s)
                    && reply.id == id
                {
                    return reply.outcome;
                }
            }
            Err(e) if e.to_string().contains("too_large") => {
                return Outcome::error(ErrorCode::BadParams, "too_large");
            }
            _ => {}
        }
        Outcome::error(ErrorCode::Failed, "Android service unavailable.")
    }
}

fn metadata(id: &str) -> Option<Value> {
    let raw = match id {
        "cast" => include_str!("../../../addons/cast/addon.json"),
        "remote" => include_str!("../../../addons/remote/addon.json"),
        "lab" => include_str!("../../../addons/lab/addon.json"),
        "podcasts" => include_str!("../../../addons/podcasts/addon.json"),
        "dj" => include_str!("../../../addons/dj/addon.json"),
        "downloader" => include_str!("../../../addons/downloader/addon.json"),
        _ => return None,
    };
    serde_json::from_str(raw).ok()
}
pub fn built_in(id: &str) -> bool {
    cfg!(feature = "full") && matches!(id, "cast" | "remote" | "podcasts")
}
async fn connect(core: &Core, native: &PluginHandle<Wry>, name: &str) -> Option<()> {
    let owner: EngineId = name.parse().ok()?;
    let mut info = metadata(name)?;
    if name == "dj" {
        info["uses"]["genius"] = json!("*");
        info["permissions"].as_array_mut()?.extend([
            json!({"name":"playlists.read"}),
            json!({"name":"genius.read"}),
        ]);
    }
    let hello = native
        .run_mobile_plugin_async::<String>("connectAddon", json!({"id":name}))
        .await
        .ok()?;
    let Envelope::Reply(Reply {
        id: 0,
        outcome: Outcome::Ok(value),
    }) = serde_json::from_str(&hello).ok()?
    else {
        return None;
    };
    let mut list: Vec<Manifest> = serde_json::from_value(value["engines"].clone()).ok()?;
    list.retain(|m| m.id.as_str() != "lab.filters");
    if list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>()
        != if name == "dj" {
            vec!["dj", "dj.ai"]
        } else {
            vec![name]
        }
    {
        return None;
    }
    let requested: BTreeSet<String> = info["permissions"]
        .as_array()?
        .iter()
        .filter_map(|p| p["name"].as_str().map(String::from))
        .collect();
    let mut access = AddonAccess {
        uses: BTreeMap::new(),
        grants: requested.clone(),
        requested,
    };
    for (key, v) in info["uses"].as_object()? {
        access
            .uses
            .insert(key.parse().ok()?, v.as_str()?.parse().ok()?);
    }
    for mut manifest in list {
        manifest.depends_on.clear();
        manifest.module = Some(owner.clone());
        let primary = manifest.id == owner;
        let proxy = Box::new(Proxy {
            manifest,
            owner: owner.clone(),
            native: native.clone(),
        });
        let result = if primary {
            core.install_addon(
                proxy,
                AddonAccess {
                    uses: access.uses.clone(),
                    requested: access.requested.clone(),
                    grants: access.grants.clone(),
                },
            )
            .await
        } else {
            core.install_dyn(proxy).await
        };
        if result.is_err() {
            return None;
        }
    }
    Some(())
}
async fn disconnect(core: &Core, native: &PluginHandle<Wry>, name: &str) {
    if name == "dj" {
        let _ = core.remove(&"dj.ai".parse().unwrap()).await;
    }
    if let Ok(id) = name.parse() {
        let _ = core.remove(&id).await;
    }
    let _ = native
        .run_mobile_plugin_async::<bool>("disconnectAddon", json!({"id":name}))
        .await;
}
pub fn start(core: Core, native: PluginHandle<Wry>) {
    if HOST.set(core.clone()).is_err() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let mut active = BTreeSet::<String>::new();
        let mut retried = BTreeSet::new();
        loop {
            if let Ok(rows) = native
                .run_mobile_plugin_async::<Vec<Value>>("installed", json!({}))
                .await
            {
                let mut seen = BTreeSet::new();
                for row in rows {
                    let Some(name) = row["id"].as_str() else {
                        continue;
                    };
                    if built_in(name) || metadata(name).is_none() {
                        continue;
                    }
                    seen.insert(name.to_string());
                    if active.contains(name) && row["enabled"] == true {
                        continue;
                    }
                    if active.remove(name) {
                        disconnect(&core, &native, name).await;
                        if !retried.insert(name.to_owned()) {
                            continue;
                        }
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    } else if retried.contains(name) {
                        continue;
                    }
                    if connect(&core, &native, name).await.is_some() {
                        active.insert(name.to_owned());
                    } else {
                        disconnect(&core, &native, name).await;
                        retried.insert(name.to_owned());
                    }
                }
                for name in active.difference(&seen) {
                    disconnect(&core, &native, name).await
                }
                active.retain(|n| seen.contains(n));
                retried.retain(|n| seen.contains(n));
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}
