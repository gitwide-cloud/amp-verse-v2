use amp_core::Core;
use amp_engine_sdk::*;
use serde_json::{Value, json};
use tauri::{
    AppHandle, Manager, Wry,
    plugin::{Builder, PluginHandle, TauriPlugin},
};

#[tauri::command]
pub async fn request_media_permission(app: AppHandle) -> String {
    app.state::<PluginHandle<Wry>>()
        .run_mobile_plugin_async::<String>("mediaPermission", json!({}))
        .await
        .unwrap_or_else(|_| "denied".into())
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
    if request_media_permission(app).await != "granted" {
        return Err("AMP Verse isn't allowed to read music on this phone.");
    }
    Ok(Some(path))
}

pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new("ampupdates")
        .setup(|app, api| {
            let native =
                api.register_android_plugin("cloud.gitwide.ampverse.v2", "UpdatesPlugin")?;
            app.manage(native);
            Ok(())
        })
        .build()
}

#[derive(Clone)]
struct Mobile(PluginHandle<Wry>);

#[async_trait::async_trait]
impl Engine for Mobile {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "addons".parse().unwrap(),
            module: None,
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                MethodSpec::local("list"),
                MethodSpec {
                    timeout_ms: 25000,
                    ..MethodSpec::local("catalog")
                },
            ]
            .into_iter()
            .chain(app_updates::methods())
            .collect(),
            topics: vec![],
            topic_permissions: Default::default(),
            depends_on: vec!["updater".parse().unwrap()],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn stop(&mut self) {}
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        if let Some(reply) = app_updates::route(&req, ctx).await {
            return reply;
        }
        match req.method.as_str() {
            "list" | "catalog" => {
                let Ok(Value::Array(mut rows)) = self
                    .0
                    .run_mobile_plugin_async::<Value>("installed", json!({}))
                    .await
                else {
                    return Outcome::error(ErrorCode::Failed, "Cannot list Android add-ons.");
                };
                rows.retain(|row| !row["id"].as_str().is_some_and(crate::services::built_in));
                if req.method == "list" {
                    return Outcome::Ok(Value::Array(rows));
                }
                match amp_updater::android_catalog(&rows).await {
                    Ok(mut data) => {
                        if let Some(entries) = data["addons"].as_array_mut() {
                            entries.retain(|row| {
                                !row["id"].as_str().is_some_and(crate::services::built_in)
                            });
                        }
                        Outcome::Ok(data)
                    }
                    Err(err) => Outcome::Error(err),
                }
            }
            _ => Outcome::error(ErrorCode::NotImplemented, "Unavailable on Android."),
        }
    }
}
pub async fn register(app: &AppHandle, core: &Core) -> std::io::Result<()> {
    let mobile = Mobile(app.state::<PluginHandle<Wry>>().inner().clone());
    let native = mobile.0.clone();
    let updates = app
        .path()
        .app_data_dir()
        .map_err(std::io::Error::other)?
        .join("files/amp-updates");
    core.install(move || {
        let native = native.clone();
        let updates = updates.clone();
        amp_updater::Updater::new(
            env!("CARGO_PKG_VERSION"),
            cfg!(feature = "lite"),
            move |installer| {
                let path = installer.stage_android(&updates)?;
                native
                    .run_mobile_plugin::<Value>("install", json!({"path":path}))
                    .map(|_| ())
                    .map_err(|_| {
                        ApiError::new(
                            ErrorCode::Failed,
                            "Android could not open the verified update.",
                        )
                    })
            },
        )
    })
    .await
    .map_err(|_| std::io::Error::other("Android updater failed to start"))?;
    crate::services::start(core.clone(), mobile.0.clone());
    core.install(move || mobile.clone())
        .await
        .map_err(|_| std::io::Error::other("Android manager failed to start"))?;
    Ok(())
}
