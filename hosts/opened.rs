use amp_api::{Announcement, Envelope};
use serde_json::Value;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};

#[derive(Default)]
struct Inbox {
    recipient: Option<AppHandle>,
    pending: Option<Value>,
    #[cfg(target_os = "android")]
    pair: Option<Value>,
    #[cfg(target_os = "android")]
    pair_recipient: Option<AppHandle>,
    seq: u64,
}
static INBOX: Mutex<Inbox> = Mutex::new(Inbox {
    recipient: None,
    pending: None,
    #[cfg(target_os = "android")]
    pair: None,
    #[cfg(target_os = "android")]
    pair_recipient: None,
    seq: 0,
});

#[tauri::command]
pub fn take_opened_file(app: AppHandle) -> Option<Value> {
    let mut inbox = INBOX.lock().ok()?;
    inbox.recipient = Some(app);
    inbox.pending.take()
}
#[cfg(target_os = "android")]
#[tauri::command]
pub fn take_pair_link(app: AppHandle) -> Option<Value> {
    let mut inbox = INBOX.lock().ok()?;
    inbox.pair_recipient = Some(app);
    inbox.pair.take()
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_cloud_gitwide_ampverse_v2_UpdatesPlugin_pairLink(
    mut env: jni::JNIEnv,
    _plugin: jni::objects::JObject,
    input: jni::objects::JString,
) {
    if let Ok(text) = env.get_string(&input)
        && let Some(data) = {
            let raw = String::from(text);
            if raw.starts_with('{') {
                serde_json::from_str::<Value>(&raw).ok().filter(|v| v["link"].is_string())
            } else {
                amp_common::parse_pair_link(&raw)
            }
        }
        && let Ok(mut inbox) = INBOX.lock()
    {
        if let Some(app) = inbox.pair_recipient.clone() {
            inbox.seq += 1;
            let event = Announcement {
                engine: "host".parse().unwrap(),
                topic: "host.pair_link".into(),
                seq: inbox.seq,
                data: data.clone(),
            };
            if app
                .emit_to("main", "api", Envelope::Announcement(event))
                .is_ok()
            {
                return;
            }
        }
        inbox.pair = Some(data);
    }
}

pub fn deliver(data: Value) {
    let Ok(mut inbox) = INBOX.lock() else { return };
    if let Some(app) = inbox.recipient.clone() {
        inbox.seq += 1;
        let event = Announcement {
            engine: "host".parse().unwrap(),
            topic: "host.open_file".into(),
            seq: inbox.seq,
            data: data.clone(),
        };
        if app
            .emit_to("main", "api", Envelope::Announcement(event))
            .is_ok()
        {
            return;
        }
    }
    inbox.pending = Some(data);
}
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_cloud_gitwide_ampverse_v2_UpdatesPlugin_openedFile(
    mut env: jni::JNIEnv,
    _plugin: jni::objects::JObject,
    input: jni::objects::JString,
) {
    if let Ok(text) = env.get_string(&input)
        && let Ok(data) = serde_json::from_str(&String::from(text))
    {
        deliver(data);
    }
}

#[cfg(not(target_os = "android"))]
pub fn selection(mode: &str, path: &std::path::Path) -> Option<Value> {
    if !matches!(mode, "player" | "preview" | "dj") || !path.is_absolute() || !path.is_file() {
        return None;
    }
    if !matches!(
        path.extension()?.to_str()?.to_ascii_lowercase().as_str(),
        "mp3" | "m4a" | "flac" | "wav" | "ogg" | "opus" | "aac"
    ) {
        return None;
    }
    Some(serde_json::json!({"mode":mode,"path":path.to_str()?,"name":path.file_name()?.to_str()?}))
}
#[cfg(not(target_os = "android"))]
pub fn start(app: &AppHandle) -> std::io::Result<()> {
    use std::{fs, io, path::Path, time::Duration};
    use tauri::Manager;
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(io::Error::other)?
        .join("open-with");
    fs::create_dir_all(&dir)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))?;
    let mut args = std::env::args_os().skip(1);
    let input = args.next().and_then(|arg| match arg.to_str()? {
        "--player" | "--preview" | "--dj" => {
            selection(&arg.to_str()?[2..], Path::new(&args.next()?))
        }
        _ => selection("player", Path::new(&arg)),
    });
    match lock.try_lock() {
        Err(fs::TryLockError::WouldBlock) => {
            let path = dir.join(format!("{}.tmp", std::process::id()));
            fs::write(&path, serde_json::to_vec(&input)?)?;
            fs::rename(&path, path.with_extension("open"))?;
            std::process::exit(0);
        }
        Err(fs::TryLockError::Error(e)) => return Err(e),
        Ok(()) => {}
    }
    if let Some(data) = input {
        deliver(data)
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _lock = lock;
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|ext| ext != "open")
                    || !entry.file_type().is_ok_and(|t| t.is_file())
                    || !entry.metadata().is_ok_and(|m| m.len() < 65536)
                {
                    continue;
                }
                let Ok(bytes) = fs::read(&path) else { continue };
                if fs::remove_file(path).is_err() {
                    continue;
                }
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes)
                    && let (Some(mode), Some(file)) = (v["mode"].as_str(), v["path"].as_str())
                    && let Some(data) = selection(mode, Path::new(file))
                {
                    deliver(data);
                }
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
        }
    });
    Ok(())
}

#[cfg(all(test, not(target_os = "android")))]
#[test]
fn accepts_only_local_supported_open_actions() {
    let path = std::env::temp_dir().join(format!("open-with-{}.WAV", std::process::id()));
    let file = std::fs::File::create_new(&path).unwrap();
    for mode in ["player", "preview", "dj"] {
        let payload = selection(mode, &path).unwrap();
        assert_eq!(payload["mode"], mode);
        assert_eq!(payload["path"], path.to_str().unwrap());
    }
    assert!(selection("import", &path).is_none());
    assert!(selection("dj", std::path::Path::new("relative.wav")).is_none());
    drop(file);
    std::fs::remove_file(&path).unwrap();
    assert!(selection("player", &path).is_none());
}
