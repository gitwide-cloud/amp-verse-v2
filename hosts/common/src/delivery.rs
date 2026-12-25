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
    let invalid = "Invalid downloaded audio transfer.";
    let name = loop {
        let chunk = call(
            core,
            "downloader",
            "read_completed",
            json!({ "job":job,"index":index,"offset":offset }),
        )
        .await?;
        let name = chunk["name"]
            .as_str()
            .filter(|n| safe_name(n))
            .ok_or(invalid)?;
        let length = chunk["length"].as_u64().ok_or(invalid)?;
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
    tmp.persist_noclobber(&path)
        .map_err(|_| "Could not save. Check for an existing file with the same name.")?;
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
        call(core, "library", "receive_download", json!({"path":name})).await?;
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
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
