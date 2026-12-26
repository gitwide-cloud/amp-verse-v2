use amp_api::{Origin, Outcome, Request};
use amp_core::Core;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{io::Write, path::Path};

async fn call(core: &Core, engine: &str, method: &str, params: Value) -> Result<Value, String> {
    let req = Request {
        id: 0,
        engine: engine.parse().unwrap(),
        method: method.into(),
        params,
        origin: Origin::LocalUi,
    };
    match core.request(req, Origin::LocalUi).await.outcome {
        Outcome::Ok(data) => Ok(data),
        Outcome::Error(e) => Err(e.message),
    }
}

fn safe_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    !stem.is_empty()
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|s| s.chars().count() == 1)
        })
        && !name.ends_with([' ', '.'])
        && name.len() <= 240
        && !name
            .chars()
            .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
        && name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "opus" | "webm" | "mp4"
            )
        })
}

// Re-delivering the same track (e.g. a single followed by a playlist)
// can reuse byte-identical staged audio. Never overwrite a name collision.
fn identical(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let existing = b.symlink_metadata()?;
    if !existing.is_file() || existing.len() != a.metadata()?.len() {
        return Ok(false);
    }
    let mut left = std::fs::File::open(a)?;
    let mut right = std::fs::File::open(b)?;
    let mut x = vec![0; 65536];
    let mut y = vec![0; 65536];
    loop {
        let n = left.read(&mut x)?;
        if n == 0 {
            return Ok(right.read(&mut y)? == 0);
        }
        right.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

pub async fn deliver(
    core: &Core,
    root: &Path,
    destination: &str,
    transfer_id: &str,
    job: u32,
    index: u32,
) -> Result<String, String> {
    let io = |_: std::io::Error| "Couldn't write to the selected folder.".to_owned();
    std::fs::create_dir_all(root).map_err(io)?;
    if !root.symlink_metadata().map_err(io)?.is_dir() {
        return Err("Choose a regular folder.".into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(io)?;
    let mut offset = 0u64;
    let mut expected = None;
    let mut source = Value::Null;
    let invalid = "Invalid downloaded audio transfer.";
    let name = loop {
        let chunk = call(
            core,
            "downloader",
            "read_completed",
            json!({ "job":job,"index":index,"offset":offset }),
        )
        .await?;
        if offset == 0 {
            source = chunk["source"].clone();
        }
        let name = chunk["name"]
            .as_str()
            .filter(|n| safe_name(n))
            .ok_or(invalid)?;
        let length = chunk["length"].as_u64().ok_or(invalid)?;
        if destination == "library"
            && (length > 256 * 1024 * 1024
                || name.rsplit_once('.').is_some_and(|(_, ext)| {
                    matches!(ext.to_ascii_lowercase().as_str(), "webm" | "mp4")
                }))
        {
            return Err("Library accepts audio files up to 256 MiB. Choose MP3 or M4A for video containers.".into());
        }
        if chunk["transfer_id"] != transfer_id
            || length > 4 * 1024 * 1024 * 1024
            || chunk["offset"].as_u64() != Some(offset)
            || expected.get_or_insert_with(|| (name.to_owned(), length))
                != &(name.to_owned(), length)
        {
            return Err(invalid.into());
        }
        let data = STANDARD
            .decode(chunk["data"].as_str().ok_or(invalid)?)
            .map_err(|_| invalid)?;
        if data.is_empty() || data.len() > 192 * 1024 || offset + data.len() as u64 > length {
            return Err(invalid.into());
        }
        tmp.write_all(&data).map_err(io)?;
        offset += data.len() as u64;
        if offset == length {
            break name.to_owned();
        }
    };
    tmp.as_file().sync_all().map_err(io)?;
    let path = root.join(&name);
    if let Err(conflict) = tmp.persist_noclobber(&path) {
        let same = if destination == "library"
            && conflict.error.kind() == std::io::ErrorKind::AlreadyExists
        {
            let existing = path.clone();
            tokio::task::spawn_blocking(move || identical(conflict.file.path(), &existing))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(false)
        } else {
            false
        };
        if !same {
            return Err("Could not save. Check for an existing file with the same name.".into());
        }
    }
    if destination == "lab" {
        let result = call(
            core,
            "lab",
            "import_download",
            json!({"path":path,"name":name}),
        )
        .await;
        std::fs::remove_file(path).map_err(io)?;
        result?;
    } else if destination == "library" {
        let saved = call(
            core,
            "library",
            "receive_download",
            json!({"path":name,"source":source}),
        )
        .await?;
        if saved["key"].is_string() {
            match call(core, "playlists", "source_arrived", saved).await {
                Ok(_) => (),
                Err(error) if error == "Engine is not installed." => (),
                Err(error) => return Err(error),
            }
        }
    } else if source.is_string() && matches!(destination, "folder" | "downloads") {
        let indexed = call(
            core,
            "library",
            "receive_download",
            json!({"path":name,"watched_folder":root}),
        )
        .await;
        let arrival = match indexed {
            Ok(song) if song["id"].is_string() => json!({"key":source,"id":song["id"]}),
            _ => json!({"key":source,"path":path}),
        };
        // Saving has succeeded even if Playlists isn't installed.
        let _ = call(core, "playlists", "source_arrived", arrival).await;
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_identical_existing_audio_is_reusable() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.wav");
        let b = dir.path().join("b.wav");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        assert!(!super::identical(&a, &b).unwrap());
        assert!(!super::identical(&a, dir.path()).unwrap());
        std::fs::write(&b, b"a").unwrap();
        assert!(super::identical(&a, &b).unwrap());
    }

    #[test]
    fn only_direct_audio_files() {
        assert!(super::safe_name("Beyoncé - Live.MP3"));
        for name in [
            "../bad.wav",
            "C:\\track.mp3",
            "xx:bad.mp3",
            "NUL.mp3",
            "bad.exe",
            "a/b.wav",
            ".mp3",
        ] {
            assert!(!super::safe_name(name))
        }
    }
}

// Run with AMPD_PYTHON pointing at the packaged interpreter.
// This uses a real isolated child process. All files and audio are synthetic.
#[cfg(all(test, feature = "downloader", not(target_os = "android")))]
#[tokio::test]
#[ignore = "needs staged Downloader Python runtime"]
async fn provider_to_library() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path();
    let core = Core::new(profile.to_owned()).unwrap();
    core.install(amp_library::LibraryEngine::default)
        .await
        .unwrap();
    core.install(amp_downloader::Downloader::default)
        .await
        .unwrap();
    let src = profile.join("fixture");
    std::fs::create_dir(&src).unwrap();
    std::fs::write(
        src.join("provider.py"),
        include_bytes!("../../../tools/fixtures/downloader/provider.py"),
    )
    .unwrap();
    std::fs::write(
        src.join("provider.json"),
        include_bytes!("../../../tools/fixtures/downloader/provider.json"),
    )
    .unwrap();
    for method in ["inspect_source", "add_source"] {
        call(&core, "downloader", method, json!({"path":src}))
            .await
            .unwrap();
    }
    let provider = "Offline tones";
    let inbox = profile.join("engines/library/inbox");
    for (url, count) in [
        ("https://audio.invalid/1", 1),
        ("https://audio.invalid/playlist", 5),
    ] {
        let set = call(
            &core,
            "downloader",
            "resolve",
            json!({"provider":provider,"url":url}),
        )
        .await
        .unwrap();
        let tracks = set["tracks"].as_array().unwrap();
        assert_eq!(tracks.len(), count);
        for track in tracks {
            let item = &track["item"];
            let queued = call(
                &core,
                "downloader",
                "download",
                json!({"provider":provider,"item":item,"destination":"library","format":null}),
            )
            .await
            .unwrap();
            let job = queued["job"].as_u64().unwrap() as u32;
            let transfer = tokio::time::timeout(std::time::Duration::from_secs(60), async {
                loop {
                    let jobs = call(&core, "downloader", "queue", json!({})).await.unwrap();
                    let row = jobs
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|r| r["job"] == job)
                        .unwrap();
                    assert_ne!(row["phase"], "Failed", "{row}");
                    if row["phase"] == "Finished" {
                        break row["transfer_id"].as_str().unwrap().to_owned();
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                }
            })
            .await
            .unwrap();
            let name = deliver(&core, &inbox, "library", &transfer, job, 0)
                .await
                .unwrap();
            assert!(inbox.join(name).metadata().unwrap().len() > 192 * 1024);
        }
        assert_eq!(
            call(&core, "library", "stats", json!({})).await.unwrap()["songs"],
            count
        );
    }
}
