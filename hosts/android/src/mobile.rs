use amp_core::Core;
use amp_engine_sdk::*;
use serde_json::{Value, json};
use tauri::{
    AppHandle, Manager, Wry,
    plugin::{Builder, PluginHandle, TauriPlugin},
};

#[tauri::command]
pub async fn request_music_cleanup(
    app: AppHandle,
    core: tauri::State<'_, Core>,
    id: String,
    sha256: String,
    confirm: bool,
) -> Result<String, String> {
    if !confirm || sha256.len() != 64 {
        return Err("Confirm removal of this local song first.".into());
    }
    let req = Request {
        id: 0,
        engine: "library".parse().unwrap(),
        method: "cleanup_preview".into(),
        params: json!({"id":id}),
        origin: Origin::LocalUi,
    };
    let Outcome::Ok(preview) = core.request(req, Origin::LocalUi).await.outcome else {
        return Err("The server copy could not be verified.".into());
    };
    if preview["android_confirmation"] != true || preview["sha256"] != sha256 {
        return Err("The backup changed. Check again.".into());
    }
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<String>("requestMusicCleanup", preview)
        .await
        .map_err(|_| "Could not open Android’s removal confirmation.".into())
}
#[tauri::command]
pub async fn profile_notice(window: tauri::WebviewWindow, message: String) -> bool {
    if window.label() != "main" {
        return false;
    }
    window
        .state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<bool>("profileNotice", json!({"message":message}))
        .await
        .unwrap_or(false)
}

#[tauri::command]
pub async fn request_media_permission(app: AppHandle) -> String {
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<String>("mediaPermission", json!({}))
        .await
        .unwrap_or_else(|_| "denied".into())
}

#[tauri::command]
pub async fn pick_addon(window: tauri::WebviewWindow) -> Result<bool, &'static str> {
    if window.label() != "main" {
        return Err("Open Add-ons in the main app.");
    }
    window
        .state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<bool>("pickAddon", json!({}))
        .await
        .map_err(|_| "Choose a newer Android add-on APK signed by AMP Verse. Desktop .ampaddon packages cannot run on this phone.")
}

#[tauri::command]
pub async fn pick_source(
    app: AppHandle,
    folder: Option<bool>,
) -> Result<Option<String>, &'static str> {
    let path = app
        .state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<String>("pickSource", json!({"folder":folder.unwrap_or_default()}))
        .await
        .map_err(|_| "Could not copy the source. Choose a readable source folder or ZIP up to 50 MiB and 200 files.")?;
    Ok((!path.is_empty()).then_some(path))
}

#[tauri::command]
pub async fn pick_download_folder(app: AppHandle) -> Result<Option<String>, &'static str> {
    let token = app
        .state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<String>("pickDownloadFolder", json!({}))
        .await
        .map_err(|_| "Choose a folder that allows permanent write access.")?;
    Ok((!token.is_empty()).then_some(token))
}

#[tauri::command]
pub async fn save_download(
    app: AppHandle,
    folder: String,
    transfer_id: String,
    job: u32,
    index: u32,
) -> Result<String, &'static str> {
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<String>(
            "saveDownload",
            json!({"folder":folder,"transferId":transfer_id,"job":job,"index":index}),
        )
        .await
        .map_err(
            |_| "Cannot save this download. Check free space and folder access, then try again.",
        )
}

#[tauri::command]
pub async fn save_lab_wav(
    app: AppHandle,
    recording: String,
    name: String,
    folder: Option<String>,
    start_frame: Option<u32>,
    frames: Option<u32>,
) -> Result<String, &'static str> {
    if recording.len() != 32
        || !recording.bytes().all(|c| c.is_ascii_hexdigit())
        || !matches!((start_frame, frames), (None, None) | (Some(_), Some(1..)))
    {
        return Err("Select a recording or a valid clip.");
    }
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<String>(
            "saveLabWav",
            json!({"folder":folder.as_deref().unwrap_or("downloads"),"recording":recording,"name":name,"startFrame":start_frame,"frames":frames}),
        )
        .await
        .map_err(|_| "Cannot save this WAV. Check Lab is updated, the clip range, free space and folder access.")
}

#[tauri::command]
pub async fn pick_folder(
    app: AppHandle,
    title: String,
    start: Option<String>,
) -> Result<Option<String>, &'static str> {
    let path = app
        .state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<String>("pickFolder", json!({"title":title, "start":start}))
        .await
        .map_err(|_| "Pick a folder on the phone or SD card.")?;
    if path.is_empty() {
        return Ok(None);
    }
    if title != "Add books" && request_media_permission(app).await != "granted" {
        return Err("AMP Verse isn't allowed to read music on this phone.");
    }
    Ok(Some(path))
}

pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new("ampupdates")
        .setup(|app, api| {
            let native =
                api.register_android_plugin("cloud.gitwide.ampverse.v2", "UpdatesPlugin")?;
            let vault = native.clone();
            amp_common::register_vault(move |args| {
                let command = if args["lanPermission"] == true {
                    "lanPermission"
                } else if args["pairServices"] == true {
                    "pairServices"
                } else {
                    "deviceKey"
                };
                vault.run_mobile_plugin::<String>(command, args).ok()
            });
            #[cfg(feature = "full")]
            {
                let cast = native.clone();
                amp_common::register_cast_discovery(move || {
                    cast.run_mobile_plugin::<String>("castServices", json!({}))
                        .ok()
                });
            }
            app.manage(native);
            Ok(())
        })
        .build()
}

#[derive(Clone)]
struct Mobile(PluginHandle<Wry>, std::collections::BTreeSet<String>);

#[async_trait::async_trait]
impl Engine for Mobile {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "addons".parse().unwrap(),
            module: None,
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                "list",
                "catalog",
                "install",
                "inspect",
                "enable",
                "disable",
                "retry",
                "log",
                "grant",
                "update",
                "remove",
                "refresh_services",
            ]
            .into_iter()
            .map(|m| {
                let mut spec = MethodSpec::local(m);
                spec.timeout_ms = match m {
                    "install" | "remove" | "update" => 450000,
                    "refresh_services" => 90000,
                    _ => 25000,
                };
                if m == "refresh_services" {
                    spec.allowed = vec![OriginKind::Engine]
                }
                spec
            })
            .chain(app_updates::methods())
            .collect(),
            topics: vec!["addons.changed".into(), "addons.progress".into()],
            topic_permissions: Default::default(),
            depends_on: vec!["updater".parse().unwrap()],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        let updates = ctx.clone();
        tokio::spawn(async move {
            if let Outcome::Ok(_) = updates.ask("updater", "check", json!({})).await {
                updates.announce("addons.changed", json!({"updates":true}));
            }
        });
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                if matches!(ctx.ask("addons","refresh_services",json!({})).await,Outcome::Error(e) if e.code==ErrorCode::NotInstalled)
                {
                    break;
                }
            }
        });
        Ok(())
    }
    async fn stop(&mut self) {}
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        if let Some(reply) = app_updates::route(&req, ctx).await {
            if matches!(req.method.as_str(), "app_check" | "app_set_channel")
                && matches!(&reply, Outcome::Ok(_))
            {
                ctx.announce("addons.changed", json!({"updates":true}));
            }
            return reply;
        }
        match crate::services::manage(&self.0, ctx, req, &mut self.1).await {
            Ok(data) => Outcome::Ok(data),
            Err(error) => Outcome::Error(error),
        }
    }
}
pub async fn register(app: &AppHandle, core: &Core) -> std::io::Result<()> {
    let updates = app
        .path()
        .app_data_dir()
        .map_err(std::io::Error::other)?
        .join("files/amp-updates");
    let mobile = Mobile(
        app.state::<PluginHandle<Wry>>().inner().clone(),
        Default::default(),
    );
    let native = mobile.0.clone();
    core.install(move || {
        let native = native.clone();
        let updates = updates.clone();
        amp_updater::Updater::new(
            env!("CARGO_PKG_VERSION"),
            cfg!(feature = "lite"),
            move |installer| {
                let path = installer.stage_android(&updates)?;
                match native.run_mobile_plugin::<bool>("install", json!({"path":path})) {
                    Ok(true) => Ok(()),
                    Ok(false) => Err(ApiError::new(ErrorCode::Failed, "Update cancelled. Retry when ready.")),
                    Err(_) => Err(ApiError::new(ErrorCode::Failed, "Android could not open the verified update. Check install permissions and retry.")),
                }
            },
        )
    })
    .await
    .map_err(|_| std::io::Error::other("Android updater failed to start"))?;
    crate::services::init(core.clone());
    crate::playback::start(core.clone(), mobile.0.clone());
    core.install(move || mobile.clone())
        .await
        .map_err(|_| std::io::Error::other("Android manager failed to start"))?;
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_cloud_gitwide_ampverse_v2_ServerViewActivity_closeView(
    mut env: jni::JNIEnv,
    _activity: jni::objects::JObject,
    input: jni::objects::JString,
) {
    if let Ok(value) = env.get_string(&input) {
        amp_common::close_server_view(&String::from(value));
    }
}
