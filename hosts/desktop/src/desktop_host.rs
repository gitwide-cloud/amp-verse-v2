use amp_api::{Announcement, Envelope};
use amp_common::launcher::{LauncherHost, register_launcher};
use std::sync::{Arc, OnceLock};
use tauri::{Emitter, Manager};
use tokio::sync::broadcast::Receiver;

pub struct DesktopHost {
    app: tauri::AppHandle,
    assets: tauri::AssetResolver<tauri::Wry>,
    events: OnceLock<Receiver<Announcement>>,
}
pub fn register(app: &tauri::AppHandle) -> Arc<DesktopHost> {
    let host = Arc::new(DesktopHost {
        app: app.clone(),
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
    fn open_desktop_launcher(&self) -> std::io::Result<()> {
        if let Some(window) = self.app.get_webview_window(LAUNCHER) {
            window
                .unminimize()
                .and_then(|_| window.show())
                .and_then(|_| window.set_focus())
                .map_err(std::io::Error::other)?;
            return Ok(());
        }
        let main = self
            .app
            .get_webview_window("main")
            .ok_or(std::io::ErrorKind::NotFound)?;
        let source = main.url().map_err(std::io::Error::other)?;
        tauri::WebviewWindowBuilder::new(
            &self.app,
            LAUNCHER,
            tauri::WebviewUrl::App("index.html#/launcher".into()),
        )
        .title("AMP Verse Server")
        .inner_size(490., 760.)
        .on_navigation(move |url| launcher_url(&source, url))
        .build()
        .map_err(std::io::Error::other)?;
        Ok(())
    }
    fn close_desktop_launcher(&self) {
        if let Some(window) = self.app.get_webview_window(LAUNCHER) {
            let _ = window.close();
        }
    }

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

pub const LAUNCHER: &str = "desktop-server-launcher";

// The Linux app uses tauri://localhost. URL origin() is opaque for custom schemes.
fn launcher_url(source: &tauri::Url, url: &tauri::Url) -> bool {
    source.scheme() == url.scheme()
        && source.host_str() == url.host_str()
        && source.port() == url.port()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.path(), "/" | "/index.html")
        && url.query().is_none()
}

fn launcher_method(engine: &str, method: &str) -> bool {
    matches!(
        (engine, method),
        (
            "server",
            "launcher_status"
                | "genius_ratings"
                | "set_launcher"
                | "web_status"
                | "web_pair_code"
                | "pair_start"
        ) | ("library", "scans")
    )
}
pub async fn launcher_api(
    window: &tauri::WebviewWindow,
    core: &amp_core::Core,
    envelope: Envelope,
) -> Result<(), &'static str> {
    match envelope {
        Envelope::Request(req) if launcher_method(req.engine.as_str(), &req.method) => window
            .emit_to(LAUNCHER, "api", amp_common::local_request(core, req).await)
            .map_err(|_| "Could not deliver launcher reply"),
        Envelope::Subscribe { topics } | Envelope::Unsubscribe { topics }
            if topics.iter().all(|s| s == "server.launcher") =>
        {
            Ok(())
        }
        _ => Err("Launcher API access denied."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_browse_launcher_stays_local_on_windows_and_linux() {
        for app in ["tauri://localhost/", "http://tauri.localhost/"] {
            let source = tauri::Url::parse(app).unwrap();
            assert!(launcher_url(
                &source,
                &source.join("index.html#/launcher").unwrap()
            ));
            for other in [
                "https://example.invalid/",
                "http://tauri.localhost:18790/",
                "tauri://elsewhere/",
                "file:///index.html",
            ] {
                assert!(!launcher_url(&source, &tauri::Url::parse(other).unwrap()));
            }
        }
    }
    #[test]
    fn server_browse_launcher_has_only_the_launcher_api() {
        for method in [
            "launcher_status",
            "genius_ratings",
            "set_launcher",
            "pair_start",
            "web_status",
            "web_pair_code",
        ] {
            assert!(launcher_method("server", method));
        }
        assert!(launcher_method("library", "scans"));
        for (engine, method) in [
            ("server", "desktop_host"),
            ("server", "incoming"),
            ("addons", "enable"),
            ("core", "settings.get"),
            ("library", "songs"),
        ] {
            assert!(!launcher_method(engine, method));
        }
    }
}
