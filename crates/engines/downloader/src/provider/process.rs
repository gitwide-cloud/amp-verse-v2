//! Provider driver. One request object on stdin, one response object on stdout.
//! The provider does its own networking; the core only hands it a URL and,
//! for fetch, an absolute output path to write.

use std::path::Path;
use std::process::Stdio;

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use super::{Error, Provider, Result};

fn fail(provider: &Provider, message: impl Into<String>) -> Error {
    Error::Provider {
        provider: provider.name().to_string(),
        message: message.into(),
    }
}

fn split(provider: &Provider) -> Result<(String, Vec<String>)> {
    let mut argv = provider.manifest.run.clone();
    if argv.is_empty() {
        return Err(fail(provider, "manifest has empty run"));
    }
    let entry = argv.remove(0);
    let prog = if provider.manifest.amp_runtime.as_deref() == Some("python") {
        let runtime = super::python_runtime()?;
        let script = argv
            .first_mut()
            .ok_or_else(|| fail(provider, "missing provider script"))?;
        let local = provider.dir.join(&*script).canonicalize()?;
        if !runtime.is_absolute()
            || !local.starts_with(&provider.dir)
            || !local.is_file()
            || local.extension().and_then(|v| v.to_str()) != Some("py")
        {
            return Err(fail(provider, "invalid provider script"));
        }
        *script = local.to_string_lossy().into_owned();
        argv.insert(0, "-I".into());
        runtime
    } else {
        let mut local = provider.dir.join(entry);
        if cfg!(windows) && local.extension().is_none() {
            local.set_extension("exe");
        }
        let resolved = local.canonicalize()?;
        if !resolved.starts_with(&provider.dir) || !resolved.is_file() {
            return Err(fail(provider, "invalid provider executable"));
        }
        resolved
    }
    .to_string_lossy()
    .into_owned();
    Ok((prog, argv))
}

pub(crate) async fn call(provider: &Provider, request: Value) -> Result<Value> {
    if provider.direct() {
        return super::direct::describe(provider, &request);
    }
    if provider.extractor() {
        if !cfg!(target_os = "android")
            || !provider.dir.as_os_str().is_empty()
            || !matches!(
                request["verb"].as_str(),
                Some("inspect" | "resolve" | "fetch")
            )
            || !request["url"]
                .as_str()
                .and_then(|s| url::Url::parse(s).ok())
                .is_some_and(|u| provider.accepts(&u))
        {
            return Err(fail(provider, "This link is outside the synced source."));
        }
    } else if cfg!(target_os = "android") || provider.dir.as_os_str().is_empty() {
        return Err(fail(provider, "This source needs a mobile definition."));
    }
    #[cfg(test)]
    if request["verb"] == "ping" {
        // Never launch even a synthetic provider from an engine test.
        use std::io::Write;
        let root = provider.dir.parent().unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(root.join("fixture-pings"))?
            .write_all(b"p")?;
        if std::fs::read(provider.dir.join("test.py"))? == b"# reject" {
            return Err(fail(provider, "Provider declined the request."));
        }
        return Ok(json!({"ok":true}));
    }
    #[cfg(test)]
    if provider.name() == "fixture" {
        if matches!(request["verb"].as_str(), Some("resolve" | "fetch")) {
            let expected = if request["url"] == "https://audio.invalid/opus" {
                json!("opus")
            } else {
                Value::Null
            };
            if request["audio_stream"] != expected {
                return Err(fail(provider, "wrong audio stream"));
            }
        }
        return match request["verb"].as_str() {
            Some("search") => Ok(
                json!({"items":[{"url":"https://audio.invalid/fixture","title":"Fixture"},{"url":"file:///unexpected"}]}),
            ),
            Some("resolve") => Ok(json!({"id":"01","title":"Fixture","container":"wav"})),
            Some("fetch") => {
                let path = request["out"].as_str().unwrap();
                tokio::fs::write(path, b"fixture audio bytes").await?;
                Ok(json!({}))
            }
            _ => Err(fail(provider, "unknown fixture request")),
        };
    }
    let mut command = if provider.extractor() {
        let folder = |name| {
            std::env::var_os(name)
                .map(std::path::PathBuf::from)
                .filter(|v| v.is_absolute())
                .ok_or_else(|| fail(provider, "Update Android Downloader to use this source."))
        };
        let bin = folder("AMP_EXTRACTOR_BIN")?;
        let home = folder("AMP_EXTRACTOR_HOME")?;
        let mut process = Command::from(amp_process::command(bin.join("libpython.so")));
        process
            .env_clear()
            .current_dir(&home)
            .env("AMP_QJS", bin.join("libqjs.so"))
            .env("LD_LIBRARY_PATH", home.join("usr/lib"))
            .env("PYTHONHOME", home.join("usr"))
            .env("SSL_CERT_FILE", home.join("usr/etc/tls/cert.pem"))
            .env("TMPDIR", &home)
            .env("HOME", &home)
            .args(["-s", "-B", "extract.py"]);
        process
    } else {
        let (prog, args) = split(provider)?;
        let mut process = Command::from(amp_process::command(&prog));
        process.env_clear().args(args).current_dir(&provider.dir);
        process
    };
    for name in ["SystemRoot", "TEMP", "TMP", "LANG", "SSL_CERT_FILE"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| fail(provider, format!("Cannot start source: {e}")))?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| fail(provider, "no stdin"))?;
    let stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| fail(provider, "no stdout"))?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| fail(provider, "no stderr"))?;
    let execution = async {
        let mut payload = serde_json::to_vec(&request)?;
        payload.push(b'\n');
        stdin.write_all(&payload).await?;
        drop(stdin);
        let (status, stdout, stderr) = tokio::join!(
            child.wait(),
            limited(stdout_pipe, 1_048_576),
            limited(stderr_pipe, 65_536)
        );
        Ok::<_, Error>((status?, stdout?, stderr?))
    };
    let (status, stdout_bytes, _stderr_bytes) =
        match tokio::time::timeout(provider.timeout(), execution).await {
            Ok(result) => result.map_err(|e| fail(provider, e.to_string()))?,
            Err(_) => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(fail(
                    provider,
                    format!("timed out after {}s", provider.timeout().as_secs()),
                ));
            }
        };
    if !status.success() {
        return Err(fail(provider, format!("exited unsuccessfully: {status}")));
    }
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let value: Value = serde_json::from_str(stdout.trim())
        .map_err(|_| fail(provider, "Invalid provider response."))?;
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(fail(provider, "Provider declined the request."));
    }
    Ok(value)
}

pub struct Resolved {
    pub id: String,
    pub title: String,
    pub artist: Option<String>,
    pub container: String,
}

pub(crate) async fn media_call(
    provider: &Provider,
    stream: crate::AudioStream,
    mut request: Value,
) -> Result<Value> {
    if stream != crate::AudioStream::Auto {
        if !provider.streams().contains(&stream) {
            return Err(fail(provider, "Unsupported audio stream."));
        }
        request["audio_stream"] = json!(stream);
    }
    call(provider, request).await
}
pub async fn resolve(
    provider: &Provider,
    url: &str,
    stream: crate::AudioStream,
) -> Result<Resolved> {
    let v = media_call(provider, stream, json!({ "verb": "resolve", "url": url })).await?;
    let id = v
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| fail(provider, "response has no id"))?
        .to_string();
    Ok(Resolved {
        id,
        title: v
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        artist: v.get("artist").and_then(Value::as_str).map(str::to_string),
        container: v
            .get("container")
            .and_then(Value::as_str)
            .unwrap_or("bin")
            .to_string(),
    })
}

pub async fn fetch(
    provider: &Provider,
    url: &str,
    id: &str,
    out: &Path,
    stream: crate::AudioStream,
) -> Result<u64> {
    if provider.direct() {
        return super::direct::fetch(provider, url, id, out).await;
    }
    media_call(
        provider,
        stream,
        json!({
            "verb": "fetch",
            "url": url,
            "id": id,
            "out": out.to_string_lossy(),
        }),
    )
    .await?;

    let meta = std::fs::symlink_metadata(out)
        .map_err(|_| fail(provider, "reported success but wrote no file"))?;
    if !meta.file_type().is_file() || meta.len() == 0 {
        return Err(fail(provider, "wrote a zero-byte file"));
    }
    Ok(meta.len())
}

pub async fn ping(provider: &Provider) -> Result<()> {
    call(provider, json!({ "verb": "ping" })).await.map(|_| ())
}
async fn limited(reader: impl AsyncRead + Unpin, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > limit {
        return Err(Error::Msg("provider output exceeds protocol limit".into()));
    }
    Ok(bytes)
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PlaylistItem {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub version: String,
    pub available: bool,
    #[serde(default)]
    pub quality: String,
    #[serde(default)]
    pub duration: Option<f64>,
}
/// Optional provider operation. Listing never fetches audio.
pub async fn list(provider: &Provider, url: &str) -> Result<Vec<PlaylistItem>> {
    let value = call(provider, json!({"verb":"list","url":url})).await?;
    parse_items(provider, &value)
}
fn parse_items(provider: &Provider, value: &Value) -> Result<Vec<PlaylistItem>> {
    let rows = value["items"]
        .as_array()
        .ok_or_else(|| fail(provider, "playlist response has no items"))?;
    if rows.len() > 1000 {
        return Err(fail(
            provider,
            "Playlist exceeds 1000 tracks; split it before importing",
        ));
    }
    let mut items = Vec::new();
    for row in rows {
        let available = row["available"].as_bool().unwrap_or(true);
        let url = row["url"].as_str().unwrap_or("").to_owned();
        if available {
            let parsed = url::Url::parse(&url)
                .map_err(|_| fail(provider, "Playlist contains an invalid track URL"))?;
            if !matches!(parsed.scheme(), "http" | "https") || url.len() > 2048 {
                return Err(fail(provider, "Playlist contains an unsupported track URL"));
            }
        }
        let title = row["title"]
            .as_str()
            .unwrap_or("Untitled track")
            .chars()
            .take(128)
            .collect();
        let artist = row["artist"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(64)
            .collect();
        items.push(PlaylistItem {
            title,
            url,
            artist,
            version: row["version"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(128)
                .collect(),
            available,
            quality: row["quality"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(128)
                .collect(),
            duration: row["duration"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.),
        });
    }
    if serde_json::to_vec(&items)?.len() > 500_000 {
        return Err(fail(
            provider,
            "Playlist details exceed the UI storage limit; split the list",
        ));
    }
    Ok(items)
}

/// One explicit inspection operation; it never silently switches to another verb.
pub async fn inspect(provider: &Provider, url: &str) -> Result<Value> {
    let value = call(provider, json!({"verb":"inspect","url":url})).await?;
    let kind = value["kind"]
        .as_str()
        .ok_or_else(|| fail(provider, "Inspection requires song or playlist kind"))?;
    if !matches!(kind, "song" | "playlist") {
        return Err(fail(provider, "Unsupported inspection kind"));
    }
    let text = |key: &str, limit: usize| {
        value[key]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(limit)
            .collect::<String>()
    };
    let title = text("title", 256);
    let artist = text("artist", 128);
    let quality = text("quality", 128);
    let mut rows = value.clone();
    if kind == "song" {
        rows["items"] = json!([{"title":title,"artist":artist,"url":url,"available":true,"quality":quality,"version":value["version"],"duration":value["duration"]}]);
    }
    let items = parse_items(provider, &rows)?;
    let artwork = &value["artwork"];
    let art = if matches!(artwork["mime"].as_str(), Some("image/png" | "image/jpeg"))
        && artwork["bytes"].as_array().is_some_and(|a| {
            !a.is_empty()
                && a.len() <= 49_152
                && a.iter().all(|v| v.as_u64().is_some_and(|b| b <= 255))
        }) {
        artwork.clone()
    } else {
        Value::Null
    };
    let result = json!({"kind":kind,"title":title,"artist":artist,"quality":quality,"artwork":art,"items":items});
    if serde_json::to_vec(&result)?.len() > 250_000 {
        return Err(fail(
            provider,
            "Inspection is too large; choose a smaller playlist",
        ));
    }
    Ok(result)
}
