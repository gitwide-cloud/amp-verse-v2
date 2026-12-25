//! Only the host can open a phone Library file. Pass a private temporary
//! copy to the Lab APK using the same read-only descriptor as Downloader.
use amp_api::{ApiError, ErrorCode, Origin, Outcome, Request};
use amp_core::Core;
use serde_json::{Value, json};
use std::{fs, io::Read, path::Path};
use tempfile::NamedTempFile;

fn failed() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "Could not open the recording. Check file access and free space.",
    )
}

async fn library(
    core: &Core,
    method: &str,
    params: Value,
    origin: Origin,
) -> Result<Value, ApiError> {
    let req = Request {
        id: 0,
        engine: "library".parse().unwrap(),
        method: method.into(),
        params,
        origin: origin.clone(),
    };
    match core.request(req, origin).await.outcome {
        Outcome::Ok(data) => Ok(data),
        Outcome::Error(e) => Err(e),
    }
}

fn selected(r: &Request) -> Result<&str, ApiError> {
    if r.engine.as_str() != "lab"
        || r.method != "import_song"
        || !matches!(r.origin, Origin::LocalUi)
    {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "Only an explicit Lab import can open this recording.",
        ));
    }
    r.params
        .as_object()
        .filter(|o| o.len() == 1)
        .and_then(|o| o.get("song"))
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| ApiError::new(ErrorCode::BadParams, "Choose a Library song."))
}

pub async fn stage(
    core: &Core,
    dir: &Path,
    r: &Request,
) -> Result<(NamedTempFile, Value), ApiError> {
    let id = selected(r)?;
    // Library must check Lab's grant before starting an offline download,
    // and again before handing over the verified file.
    let song = || {
        library(
            core,
            "song",
            json!({"id":id}),
            Origin::Addon {
                id: r.engine.clone(),
            },
        )
    };
    let mut row = song().await?;
    if id.starts_with("server:") && row["path"] == "" {
        let status = library(core, "download", json!({"id":id}), r.origin.clone()).await?;
        if status["state"] == "downloading" {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(90);
            loop {
                if tokio::time::Instant::now() >= deadline {
                    return Err(ApiError::new(
                        ErrorCode::Timeout,
                        "The song is still downloading. Try adding it again after it finishes.",
                    ));
                }
                tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                if library(core, "downloads", json!({}), r.origin.clone()).await?["active"] != id {
                    break;
                }
            }
        }
        row = song().await?;
        if row["path"] == "" {
            return Err(ApiError::new(
                ErrorCode::Failed,
                "Could not download the song. Check the server connection.",
            ));
        }
    }
    let source = std::path::PathBuf::from(row["path"].as_str().ok_or_else(failed)?);
    let inbox = dir.join("inbox");
    let file = tokio::task::spawn_blocking(move || copy(&source, &inbox))
        .await
        .map_err(|_| failed())??;
    let meta = json!({"title":row["title"],"tags":{"title":row["tags"]["title"],"artist":row["tags"]["artist"]}});
    Ok((file, meta))
}

fn copy(source: &Path, inbox: &Path) -> Result<NamedTempFile, ApiError> {
    const MAX: u64 = 4 * 1024 * 1024 * 1024;
    let meta = fs::symlink_metadata(source).map_err(|_| failed())?;
    if !source.is_absolute() || !meta.is_file() || !(1..=MAX).contains(&meta.len()) {
        return Err(failed());
    }
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| (1..=10).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    fs::create_dir_all(inbox).map_err(|_| failed())?;
    if !fs::symlink_metadata(inbox).is_ok_and(|m| m.is_dir()) {
        return Err(failed());
    }
    let mut file = tempfile::Builder::new()
        .prefix("source-")
        .suffix(&format!(".{ext}"))
        .tempfile_in(inbox)
        .map_err(|_| failed())?;
    let input = fs::File::open(source).map_err(|_| failed())?;
    if std::io::copy(&mut input.take(MAX + 1), &mut file).map_err(|_| failed())? != meta.len() {
        return Err(failed());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lab_import_requires_local_id_and_drops_private_copy() {
        let mut req = Request {
            id: 1,
            engine: "lab".parse().unwrap(),
            method: "import_song".into(),
            origin: Origin::LocalUi,
            params: json!({"song":"one"}),
        };
        assert_eq!(selected(&req).unwrap(), "one");
        req.params["path"] = json!("elsewhere");
        assert!(selected(&req).is_err());
        req.params = json!({"song":"one"});
        req.origin = Origin::Addon {
            id: "lab".parse().unwrap(),
        };
        assert!(selected(&req).is_err());
        let root = tempfile::tempdir().unwrap();
        let inbox = root.path().join("inbox");
        for name in ["phone.m4a", "45678"] {
            let path = root.path().join(name);
            fs::write(&path, b"fixture").unwrap();
            let temp = copy(&path, &inbox).unwrap();
            let staged = temp.path().to_owned();
            assert_eq!(staged.parent(), Some(inbox.as_path()));
            assert_eq!(fs::read(&staged).unwrap(), b"fixture");
            drop(temp);
            assert!(!staged.exists());
            assert!(path.is_file());
        }
        assert!(copy(root.path(), &inbox).is_err());
    }
}
