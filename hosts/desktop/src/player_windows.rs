//! Mini, micro and song-change toast player windows (issue 360). Each is the app's own page at
//! `#/player/<kind>`, always on top. Mini and micro remember where they were; the toast sits at
//! the bottom right of the screen and hides itself.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::Emitter;
use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

pub(crate) const KINDS: [&str; 3] = ["player-mini", "player-micro", "player-toast"];

fn place_file(app: &AppHandle) -> Option<PathBuf> {
    Some(
        app.path()
            .app_config_dir()
            .ok()?
            .join("player-windows.json"),
    )
}
fn saved(app: &AppHandle, label: &str) -> Option<(i32, i32)> {
    let text = std::fs::read_to_string(place_file(app)?).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some((
        v[label]["x"].as_i64()? as i32,
        v[label]["y"].as_i64()? as i32,
    ))
}
fn save(app: &AppHandle, label: &str, x: i32, y: i32) {
    let Some(file) = place_file(app) else { return };
    let mut v: serde_json::Value = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    v[label] = serde_json::json!({"x":x,"y":y});
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, v.to_string());
}

/// Opens (or focuses) a player window. `main` brings the main window back instead.
#[tauri::command]
pub(crate) fn open_player_window(app: AppHandle, kind: String) -> Result<(), String> {
    let close_others = |keep: &str| {
        for label in ["player-mini", "player-micro"] {
            if label != keep
                && let Some(w) = app.get_webview_window(label)
            {
                let _ = w.close();
            }
        }
    };
    if kind == "main" {
        close_others("");
        let main = app.get_webview_window("main").ok_or("No main window.")?;
        main.unminimize()
            .and_then(|_| main.show())
            .and_then(|_| main.set_focus())
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let (label, w, h) = match kind.as_str() {
        "mini" => ("player-mini", 360., 470.),
        "micro" => ("player-micro", 380., 64.),
        _ => return Err("Unknown player window.".into()),
    };
    close_others(label);
    if let Some(win) = app.get_webview_window(label) {
        win.show()
            .and_then(|_| win.set_focus())
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let win = WebviewWindowBuilder::new(
        &app,
        label,
        WebviewUrl::App(format!("index.html#/player/{kind}").into()),
    )
    .title(if kind == "mini" {
        "AMP Verse · Mini player"
    } else {
        "AMP Verse · Micro player"
    })
    .inner_size(w, h)
    .resizable(false)
    .decorations(false)
    .always_on_top(true)
    .build()
    .map_err(|e| e.to_string())?;
    if let Some((x, y)) = saved(&app, label) {
        let _ = win.set_position(PhysicalPosition::new(x, y));
    }
    let handle = app.clone();
    let name = label.to_string();
    win.on_window_event(move |e| {
        if let tauri::WindowEvent::Moved(p) = e {
            save(&handle, &name, p.x, p.y);
        }
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn close_player_window(window: tauri::WebviewWindow) -> Result<(), String> {
    if !KINDS.contains(&window.label()) {
        return Err("denied".into());
    }
    window.close().map_err(|e| e.to_string())
}

/// Shows the song-change toast for a few seconds at the bottom right. The main window only
/// calls this when the toast is turned on (Settings › Playback).
#[tauri::command]
pub(crate) fn show_song_toast(window: tauri::WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("denied".into());
    }
    let app = window.app_handle().clone();
    let label = "player-toast";
    let win = match app.get_webview_window(label) {
        Some(w) => w,
        None => WebviewWindowBuilder::new(
            &app,
            label,
            WebviewUrl::App("index.html#/player/toast".into()),
        )
        .title("AMP Verse · Now playing")
        .inner_size(340., 84.)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?,
    };
    if let Ok(Some(monitor)) = win.primary_monitor() {
        let area = monitor.work_area();
        let size = win.outer_size().map_err(|e| e.to_string())?;
        let x = area.position.x + area.size.width as i32 - size.width as i32 - 16;
        let y = area.position.y + area.size.height as i32 - size.height as i32 - 16;
        let _ = win.set_position(PhysicalPosition::new(x, y));
    }
    let _ = win.emit("amp-toast", ());
    win.show().map_err(|e| e.to_string())?;
    // Only the latest toast's timer hides it, so quick song changes keep it up.
    static SHOWN: AtomicU64 = AtomicU64::new(0);
    let mine = SHOWN.fetch_add(1, Ordering::Relaxed) + 1;
    let hide = win.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(4500)).await;
        if SHOWN.load(Ordering::Relaxed) == mine {
            let _ = hide.hide();
        }
    });
    Ok(())
}
