use amp_api::{ApiError, ErrorCode, Origin, Outcome, Request};
use amp_core::Core;
use amp_updater::{Installer, Updater};
use serde_json::{Value, json};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW,
};

type Pending = Mutex<Option<Installer>>;

fn prompt(text: &str, confirm: bool) -> bool {
    let title: Vec<_> = "AMP Verse update".encode_utf16().chain([0]).collect();
    let body: Vec<_> = text.encode_utf16().chain([0]).collect();
    let flags = if confirm {
        MB_YESNO | MB_DEFBUTTON2
    } else {
        MB_OK
    };
    // Both UTF-16 buffers stay alive until the synchronous Windows dialog closes.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            flags | MB_ICONWARNING,
        ) == IDYES
    }
}
async fn call(core: &Core, method: &str, params: Value) -> Outcome {
    core.request(
        Request {
            id: 1,
            engine: "addons".parse().unwrap(),
            method: format!("app_{method}"),
            params,
            origin: Origin::LocalUi,
        },
        Origin::LocalUi,
    )
    .await
    .outcome
}

pub async fn register(app: &AppHandle, core: &Core) -> std::io::Result<()> {
    let (send, mut receive) = tokio::sync::mpsc::channel::<Installer>(1);
    let lite = !cfg!(feature = "full");
    core.install(move || {
        let send = send.clone();
        Updater::new(env!("CARGO_PKG_VERSION"), lite, move |installer| {
            send.try_send(installer)
                .map_err(|_| ApiError::new(ErrorCode::Busy, "An update is already pending."))
        })
    })
    .await
    .map_err(|_| std::io::Error::other("Desktop updater failed to start"))?;
    app.manage(Pending::default());
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(installer) = receive.recv().await {
            let message = format!(
                "AMP Verse {} is ready. The installer is unsigned. Its SHA-256 matches GitHub.\n\nStop playback, close AMP Verse and install now?",
                installer.tag()
            );
            if tauri::async_runtime::spawn_blocking(move || prompt(&message, true))
                .await
                .unwrap_or(false)
            {
                if let Ok(mut slot) = handle.state::<Pending>().lock() {
                    *slot = Some(installer);
                } else {
                    continue;
                }
                handle.exit(0);
                break;
            }
        }
    });
    if !cfg!(debug_assertions) && std::env::var_os("AMP_TEST_PROFILE").is_none() {
        let core = core.clone();
        tauri::async_runtime::spawn(async move {
            let Outcome::Ok(update) = call(&core, "check", json!({})).await else {
                return;
            };
            let Some(tag) = update["tag"].as_str() else {
                return;
            };
            let edition = if lite { "Lite" } else { "Full" };
            let message = format!(
                "AMP Verse {edition} {tag} is available from GitHub. Download the unsigned installer? You can decide when to restart after the download."
            );
            if tauri::async_runtime::spawn_blocking(move || prompt(&message, true))
                .await
                .unwrap_or(false)
                && let Outcome::Error(error) = call(&core, "install", json!({"tag":tag})).await
            {
                tauri::async_runtime::spawn_blocking(move || prompt(&error.message, false))
                    .await
                    .ok();
            }
        });
    }
    Ok(())
}

pub fn on_exit(app: &AppHandle) {
    let installer = app
        .try_state::<Pending>()
        .and_then(|state| state.lock().ok()?.take());
    if let Some(installer) = installer
        && let Err(error) = installer.launch()
    {
        prompt(&error.message, false);
    }
}
