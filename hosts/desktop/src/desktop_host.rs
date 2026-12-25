use amp_api::Announcement;
use amp_common::launcher::{LauncherHost, register_launcher};
use std::sync::{Arc, OnceLock};
use tokio::sync::broadcast::Receiver;

pub struct DesktopHost {
    assets: tauri::AssetResolver<tauri::Wry>,
    events: OnceLock<Receiver<Announcement>>,
}
pub fn register(app: &tauri::AppHandle) -> Arc<DesktopHost> {
    let host = Arc::new(DesktopHost {
        assets: app.asset_resolver(),
        events: OnceLock::new(),
    });
    register_launcher(host.clone());
    host
}
impl DesktopHost {
    pub fn attach(&self, core: &amp_core::Core) {
        let _ = self.events.set(core.subscribe());
    }
}
impl LauncherHost for DesktopHost {
    fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({"version":env!("CARGO_PKG_VERSION")})
    }
    fn web_events(&self) -> Option<Receiver<Announcement>> {
        Some(self.events.get()?.resubscribe())
    }
    fn web_asset(&self, path: &str) -> Option<(String, Vec<u8>)> {
        if cfg!(debug_assertions)
            || path.contains("..")
            || path.contains('\\')
            || path.starts_with('/')
        {
            return None;
        }
        let asset = self.assets.get(path.to_owned())?;
        Some((asset.mime_type, asset.bytes))
    }
    fn startup(&self, _: Option<bool>) -> std::io::Result<bool> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    fn replace(&self, _: std::net::TcpListener) {}
}
