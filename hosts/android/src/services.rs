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
// The DJ service serializes host calls. Keep one authorized station snapshot
// while its IDs cross Binder, without regenerating the station on every page.
static DJ_LIST: Mutex<Option<shelf_pages::Pages>> = Mutex::new(None);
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
                if name == "dj" && r.engine.as_str() == "playlists" && r.method == shelf_pages::NEXT
                {
                    let offset = usize::try_from(r.params["offset"].as_u64()?).ok()?;
                    let data = DJ_LIST.lock().ok()?.as_mut()?.page(r.id, offset)?;
                    return Some(env.byte_array_from_slice(&data).ok()?.into_raw());
                }
                let paged = name == "dj" && shelf_pages::dj_list(&r);
                let request_id = r.id;
                let reply =
                    tauri::async_runtime::block_on(HOST.get()?.request(r, Origin::Addon { id }));
                let data = serde_json::to_vec(&Envelope::Reply(reply)).ok()?;
                let data = if paged {
                    DJ_LIST
                        .lock()
                        .ok()?
                        .get_or_insert_with(Default::default)
                        .start(request_id, data)?
                } else {
                    data
                };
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
    reviewed_direct: Option<String>,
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
    async fn handle(&mut self, mut r: Request, ctx: &Ctx) -> Outcome {
        if self.owner.as_str() == "downloader" && r.method == "sync_sources" {
            if !matches!(&r.origin,Origin::Engine{engine} if engine.as_str()=="server") {
                return Outcome::error(ErrorCode::Denied, "Only Server can sync sources.");
            }
            // Request.origin is stripped on decode. Use the private method on the signed Binder link.
            r.method = "internal.sync_sources".into();
        }
        // Older service APKs cannot prove support for declarative packages.
        let inspect = self.owner.as_str() == "downloader" && r.method == "inspect_source";
        if inspect {
            self.reviewed_direct = None;
        }
        if self.owner.as_str() == "downloader"
            && r.method == "add_source"
            && !self
                .reviewed_direct
                .take()
                .is_some_and(|path| r.params["path"] == path)
        {
            return Outcome::error(
                ErrorCode::Denied,
                "Select and inspect a direct audio ZIP. Android cannot run desktop programs.",
            );
        }
        if self.owner.as_str() == "bookshelf"
            && let Origin::Engine { engine } = &r.origin
            && !matches!(
                (engine.as_str(), r.method.as_str()),
                ("player", "set_position" | "read_track")
                    | ("library", "folders" | "organize_sources")
                    | ("server", "sync_catalog" | "invalidate_catalog")
            )
        {
            return Outcome::error(ErrorCode::Denied, "Access to Bookshelf was denied.");
        }
        // Keep the private file alive until callFile has consumed its descriptor.
        let _staged = if self.owner.as_str() == "lab" && r.method == "import_song" {
            let Some(core) = HOST.get() else {
                return Outcome::error(ErrorCode::NotInstalled, "Library is unavailable.");
            };
            let (file, mut meta) =
                match amp_common::lab_import::stage(core, &ctx.data_dir(), &r).await {
                    Ok(file) => file,
                    Err(e) => return Outcome::Error(e),
                };
            r.method = "import_download".into();
            meta["path"] = json!(file.path());
            meta["name"] = json!(file.path().file_name().and_then(|n| n.to_str()));
            r.params = meta;
            Some(file)
        } else {
            None
        };
        let paged = shelf_pages::supported(&r) && r.params.is_object();
        if paged {
            r.params[shelf_pages::ENABLE] = json!(true)
        }
        let mut pages = shelf_pages::Reader::default();
        loop {
            let Ok(data) = serde_json::to_string(&Envelope::Request(r.clone())) else {
                return Outcome::error(ErrorCode::BadParams, "Invalid Android request.");
            };
            if data.len() > LIMIT {
                return Outcome::error(ErrorCode::BadParams, "too_large");
            }
            let result = self
                .native
                .run_mobile_plugin_async::<String>(
                    "callAddon",
                    json!({"id":self.owner,"data":data}),
                )
                .await;
            match result {
                Ok(s) if s.len() <= LIMIT => {
                    let Ok(Envelope::Reply(reply)) = serde_json::from_str(&s) else {
                        break;
                    };
                    if reply.id != r.id {
                        break;
                    }
                    if inspect
                        && let Outcome::Ok(review) = &reply.outcome
                        && review["runtime"] == "direct"
                    {
                        self.reviewed_direct = r.params["path"].as_str().map(str::to_owned);
                    }
                    if !paged {
                        return reply.outcome;
                    }
                    match pages.accept(&r, reply) {
                        Some(shelf_pages::Step::Done(result)) => return result,
                        Some(shelf_pages::Step::Next(next)) => r = next,
                        None => break,
                    }
                }
                Err(e) if e.to_string().contains("too_large") => {
                    return Outcome::error(ErrorCode::BadParams, "too_large");
                }
                _ => break,
            }
        }
        Outcome::error(ErrorCode::Failed, "Android service unavailable.")
    }
}

fn metadata(id: &str) -> Option<Value> {
    let raw = match id {
        "cast" => include_str!("../../../addons/cast/addon.json"),
        "remote" => include_str!("../../../addons/remote/addon.json"),
        "lab" => include_str!("../../../addons/lab/addon.json"),
        "bookshelf" => include_str!("../../../addons/bookshelf/addon.json"),
        "podcasts" => include_str!("../../../addons/podcasts/addon.json"),
        "dj" => include_str!("../../../addons/dj/addon.json"),
        "downloader" => include_str!("../../../addons/downloader/addon.json"),
        _ => return None,
    };
    let mut info: Value = serde_json::from_str(raw).ok()?;
    if id == "lab" {
        info["uses"].as_object_mut()?.remove("bookshelf");
        info["permissions"]
            .as_array_mut()?
            .retain(|p| p["name"] != made_books::PERMISSION);
    }
    if id == "bookshelf" {
        // Android has no speech worker. Do not expose the desktop grant or load
        // previously bulk-granted access into the native add-on's Core policy.
        info["uses"].as_object_mut()?.remove("podcasts");
        info["permissions"]
            .as_array_mut()?
            .retain(|p| p["name"] != podcast_cues::PERMISSION);
    }
    if id == "dj" {
        info["uses"]["lab"] = json!("*");
    }
    Some(info)
}
pub fn built_in(id: &str) -> bool {
    cfg!(feature = "full") && matches!(id, "cast" | "remote" | "podcasts")
}
async fn connect(
    core: &Core,
    native: &PluginHandle<Wry>,
    name: &str,
    settings: &Value,
) -> Option<()> {
    let owner: EngineId = name.parse().ok()?;
    let info = metadata(name)?;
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
        grants: requested
            .iter()
            .filter(|p| settings[name]["grants"][p.as_str()] == true)
            .cloned()
            .collect(),
        requested,
    };
    for (key, v) in info["uses"].as_object()? {
        access
            .uses
            .insert(key.parse().ok()?, v.as_str()?.parse().ok()?);
    }
    // Only the signed DJ can discover the active Labs controls. No audio crosses Binder.
    if name == "dj" {
        access.requested.insert("lab.filters".into());
        access.grants.insert("lab.filters".into());
    }
    for mut manifest in list {
        manifest.methods.retain(|spec| {
            spec.allowed.contains(&OriginKind::LocalUi)
                || (name == "downloader"
                    && spec.name == "sync_sources"
                    && spec.allowed.contains(&OriginKind::Engine))
        });
        for spec in &mut manifest.methods {
            spec.allowed
                .retain(|origin| matches!(origin, OriginKind::LocalUi | OriginKind::Engine));
        }
        if name == "bookshelf" {
            manifest
                .methods
                .retain(|m| !matches!(m.name.as_str(), "share" | "organize_transfer"));
            for spec in manifest.methods.iter_mut().filter(|m| {
                matches!(
                    m.name.as_str(),
                    "read_track" | "organize_sources" | "sync_catalog" | "invalidate_catalog"
                )
            }) {
                spec.allowed = vec![OriginKind::Engine];
            }
        }
        if name == "bookshelf"
            && let Some(spec) = manifest
                .methods
                .iter_mut()
                .find(|m| m.name == "set_position")
        {
            spec.allowed.push(OriginKind::Engine);
        }
        if name == "lab"
            && let Some(spec) = manifest.methods.iter_mut().find(|m| m.name == "filters")
        {
            spec.allowed.push(OriginKind::Addon);
            spec.permission = Some("lab.filters".into());
            spec.addon_doc = Some(AddonDoc {
                params: json!({"type":"object","additionalProperties":false}),
                reply: json!({"type":"array","items":{"type":"string"}}),
                params_example: json!({}),
                reply_example: json!(["set_robot"]),
            });
        }
        manifest.depends_on.clear();
        manifest.module = Some(owner.clone());
        let primary = manifest.id == owner;
        let proxy = Box::new(Proxy {
            manifest,
            owner: owner.clone(),
            native: native.clone(),
            reviewed_direct: None,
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

pub fn init(core: Core) {
    let _ = HOST.set(core);
}

fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "Android service unavailable. Try again.")
}
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Choose an Android add-on.")
}
fn details(row: &mut Value, settings: &Value) -> Result<(), ApiError> {
    let id = row["id"].as_str().ok_or_else(bad)?.to_owned();
    let info = metadata(&id).ok_or_else(bad)?;
    row["uses"] = info["uses"].clone();
    row["permissions"] = info["permissions"].clone();
    for p in row["permissions"].as_array_mut().ok_or_else(bad)? {
        let key = p["name"].as_str().ok_or_else(bad)?.to_owned();
        p["label"] = p["why"].clone();
        p["granted"] = json!(settings[&id]["grants"][&key] == true);
        p["new"] = json!(false);
    }
    row["update"] = Value::Null;
    if row["enabled"] != true && settings[&id]["enabled"] == true {
        row["state"] = json!("unavailable")
    }
    Ok(())
}

pub async fn manage(
    native: &PluginHandle<Wry>,
    ctx: &Ctx,
    req: Request,
    retried: &mut BTreeSet<String>,
) -> Result<Value, ApiError> {
    let core = HOST.get().ok_or_else(failed)?;
    let mut settings = ctx.settings().get();
    let mut rows = native
        .run_mobile_plugin_async::<Vec<Value>>("installed", json!({}))
        .await
        .map_err(|_| failed())?;
    rows.retain(|row| {
        row["id"]
            .as_str()
            .is_some_and(|name| !built_in(name) && metadata(name).is_some())
    });
    for row in &mut rows {
        details(row, &settings)?;
    }
    let method = req.method.as_str();
    if method == "refresh_services" {
        if !matches!(req.origin,Origin::Engine{ref engine} if engine.as_str()=="addons") {
            return Err(bad());
        }
        for name in [
            "cast",
            "remote",
            "dj",
            "lab",
            "downloader",
            "podcasts",
            "bookshelf",
        ] {
            if built_in(name) || settings[name]["enabled"] != true {
                continue;
            }
            let id: EngineId = name.parse().map_err(|_| bad())?;
            let found = rows.iter().find(|r| r["id"] == name);
            if found.is_some_and(|r| r["enabled"] == true) {
                continue;
            }
            if core.engine_status(&id).is_some() {
                disconnect(core, native, name).await;
                if found.is_none() {
                    settings[name] = Value::Null;
                    ctx.settings().set(settings.clone())?;
                    continue;
                }
                if !retried.insert(name.to_owned()) {
                    continue;
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            } else if retried.contains(name) || found.is_none() {
                continue;
            }
            if connect(core, native, name, &settings).await.is_none() {
                disconnect(core, native, name).await;
                retried.insert(name.to_owned());
            } else if name == "downloader" {
                ctx.ask("server", "downloader_ready", json!({})).await;
            }
            ctx.announce("addons.changed", json!({"id":name}));
        }
        return Ok(Value::Null);
    }
    if method == "list" {
        amp_updater::mark_android_updates(&mut rows);
        return Ok(Value::Array(rows));
    }
    if method == "catalog" || method == "inspect" {
        let mut catalog = amp_updater::android_catalog(&rows).await?;
        let entries = catalog["addons"].as_array_mut().ok_or_else(failed)?;
        entries.retain(|r| r["id"].as_str().is_some_and(|n| !built_in(n)));
        if method == "catalog" {
            return Ok(catalog);
        }
        let entry = entries
            .iter()
            .find(|e| e["id"] == req.params["id"])
            .ok_or_else(bad)?;
        let mut info = json!({"id":entry["id"],"name":entry["name"],"version":entry["version"],"publisher":{"name":"AMP Verse"},"official":true,"size_bytes":entry["size"],"enabled":false,"state":"stopped","runs_on":"Android","provides":["engine"],"needs":[],"skin_tokens":[],"skin_parts":[],"warnings":[],"trust":"Android will check the APK signature and ask for confirmation.","description":"Download and install (Android will ask to confirm)"});
        details(&mut info, &settings)?;
        return Ok(info);
    }
    let name = req.params["id"]
        .as_str()
        .filter(|n| !built_in(n) && metadata(n).is_some())
        .ok_or_else(bad)?;
    let id: EngineId = name.parse().map_err(|_| bad())?;
    let row = rows.iter().find(|r| r["id"] == name);
    let args = json!({"id":name,"removed":method=="remove"});
    if matches!(method, "install" | "update") {
        let dir = std::path::PathBuf::from(
            native
                .run_mobile_plugin_async::<String>("addonStaging", json!({}))
                .await
                .map_err(|_| failed())?,
        );
        let apk = amp_updater::android_addon(ctx, name)
            .await?
            .stage_android(&dir.join(name))?;
        let result = native
            .run_mobile_plugin_async::<bool>("install", json!({"path":apk,"addon":name}))
            .await;
        let _ = tokio::fs::remove_file(apk).await;
        if !result.map_err(|_| failed())? {
            return Err(ApiError::new(
                ErrorCode::Failed,
                "Not installed. You can try again any time.",
            ));
        }
        ctx.announce("addons.changed", args);
        let mut current = native
            .run_mobile_plugin_async::<Vec<Value>>("installed", json!({}))
            .await
            .map_err(|_| failed())?
            .into_iter()
            .find(|r| r["id"] == name)
            .ok_or_else(failed)?;
        details(&mut current, &settings)?;
        return Ok(current);
    }
    let row = row.ok_or_else(bad)?;
    match method {
        "log" => return Ok(json!(core.addon_log(&id).map_err(|_| failed())?)),
        "grant" => {
            let key = req.params["permission"].as_str().ok_or_else(bad)?;
            let on = req.params["on"].as_bool().ok_or_else(bad)?;
            if !row["permissions"]
                .as_array()
                .is_some_and(|p| p.iter().any(|v| v["name"] == key))
            {
                return Err(bad());
            }
            settings[name]["grants"][key] = json!(on);
            ctx.settings().set(settings)?;
            if core.engine_status(&id).is_some() {
                core.grant(&id, key, on)?
            }
        }
        "enable" | "retry" => {
            retried.remove(name);
            if core.engine_status(&id).is_none()
                && connect(core, native, name, &settings).await.is_none()
            {
                disconnect(core, native, name).await;
                return Err(failed());
            }
            if name == "downloader" {
                ctx.ask("server", "downloader_ready", json!({})).await;
            }
            settings[name]["enabled"] = json!(true);
            if let Err(err) = ctx.settings().set(settings) {
                disconnect(core, native, name).await;
                return Err(err);
            }
        }
        "disable" | "remove" => {
            if method == "remove" {
                if !native
                    .run_mobile_plugin_async::<bool>("removeAddon", args.clone())
                    .await
                    .map_err(|_| failed())?
                {
                    return Err(ApiError::new(ErrorCode::Failed, "Removal cancelled."));
                }
                settings[name] = Value::Null;
            } else {
                settings[name]["enabled"] = json!(false);
            }
            disconnect(core, native, name).await;
            ctx.settings().set(settings)?;
        }
        _ => return Err(bad()),
    }
    ctx.announce("addons.changed", args);
    Ok(json!({"id":name}))
}
