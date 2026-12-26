//! Cleanup only applies to a verified, disposable local copy. The server is read-only here.
use super::*;
use sha2::{Digest, Sha256};

fn local_hash(path: &Path) -> Result<String, ApiError> {
    let parent = path.parent().ok_or_else(bad)?;
    if !parent.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Err(missing());
    }
    let mut h = Sha256::new();
    std::io::copy(
        &mut std::fs::File::open(path).map_err(|_| missing())?,
        &mut h,
    )
    .map_err(|_| failed())?;
    Ok(format!("{:x}", h.finalize()))
}

pub(super) async fn verified(ctx: &Ctx, id: &str, path: PathBuf) -> Result<String, ApiError> {
    let (source, raw) = id
        .strip_prefix("server:")
        .and_then(|s| s.split_once(':'))
        .ok_or_else(bad)?;
    if source.len() != 64 || !source.bytes().all(|b| b.is_ascii_hexdigit()) || raw.is_empty() {
        return Err(bad());
    }
    let Outcome::Ok(Value::String(remote)) = ctx
        .ask(
            "server",
            "fetch_catalog",
            json!({"source":source,"hash_id":raw}),
        )
        .await
    else {
        return Err(ApiError::new(
            ErrorCode::Failed,
            "Reconnect to your paired server to verify this copy.",
        ));
    };
    let local = tokio::task::spawn_blocking(move || local_hash(&path))
        .await
        .map_err(|_| failed())??;
    if local != remote {
        return Err(ApiError::new(
            ErrorCode::Denied,
            "The copies differ. The local file was kept.",
        ));
    }
    Ok(local)
}

impl LibraryEngine {
    pub(super) async fn cleanup(&mut self, mut req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
        if req.method == "cleanup_candidates" {
            let files = self
                .offline
                .saved
                .values()
                .map(|t| json!({"id":t.id,"title":t.title,"bytes":t.size}))
                .collect::<Vec<_>>();
            return Ok(json!({"files":files}));
        }
        let id = req.params["id"].as_str().ok_or_else(bad)?;
        if req.method == "cleanup_preview" && !id.starts_with("server:") {
            return client_backup::original_preview(self, ctx, id).await;
        }
        let file = self.offline.saved_path(ctx, id).ok_or_else(missing)?;
        let hash = verified(ctx, id, file).await?;
        if req.method == "cleanup_preview" {
            return Ok(
                json!({"id":id,"backed_up":true,"sha256":hash,"bytes":self.offline.saved[id].size}),
            );
        }
        if req.params["confirm"] != true || req.params["sha256"] != hash {
            return Err(bad());
        }
        req.method = "remove_download".into();
        self.offline(&req, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_exact_current_server_copy_can_be_cleaned() {
        let tmp = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(amp_engine_sdk::FakeCore::default());
        let ctx = core.ctx("library".parse().unwrap(), tmp.path().into());
        let id = format!("server:{}:test", "a".repeat(64));
        let file = tmp.path().join("fixture");
        std::fs::write(&file, b"first").unwrap();
        assert!(verified(&ctx, &id, file.clone()).await.is_err());
        let h = local_hash(&file).unwrap();
        core.replies
            .lock()
            .unwrap()
            .insert("server.fetch_catalog".into(), Outcome::Ok(json!(h)));
        assert_eq!(verified(&ctx, &id, file.clone()).await.unwrap(), h);
        std::fs::write(&file, b"other").unwrap();
        assert!(verified(&ctx, &id, file.clone()).await.is_err());
        assert!(verified(&ctx, "local", file.clone()).await.is_err());
        assert_eq!(std::fs::read(file).unwrap(), b"other");
    }
    #[tokio::test]
    async fn deletion_requires_confirmation_and_an_unchanged_pair() {
        let tmp = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(amp_engine_sdk::FakeCore::default());
        let ctx = core.ctx("library".parse().unwrap(), tmp.path().into());
        let id = format!("server:{}:fixture", "a".repeat(64));
        let dir = ctx.data_dir().join("downloads");
        std::fs::create_dir_all(&dir).unwrap();
        let audio = dir.join(format!("{:x}", Sha256::digest(id.as_bytes())));
        std::fs::write(&audio, b"sound").unwrap();
        let meta = audio.with_extension("json");
        std::fs::write(
            &meta,
            json!({"id":id,"size":5,"title":"Generated"}).to_string(),
        )
        .unwrap();
        let mut engine = LibraryEngine {
            offline: offline::Offline::load(&ctx),
            ..Default::default()
        };
        let mut req = Request {
            id: 1,
            engine: "library".parse().unwrap(),
            method: "cleanup_preview".into(),
            origin: Origin::LocalUi,
            params: json!({"id":id}),
        };
        let hash = local_hash(&audio).unwrap();
        core.replies
            .lock()
            .unwrap()
            .insert("server.fetch_catalog".into(), Outcome::Ok(json!(hash)));
        let preview = engine.run(req.clone(), &ctx).await.unwrap();
        assert_eq!(preview["backed_up"], true);
        req.method = "cleanup_remove".into();
        req.params = preview;
        assert!(engine.run(req.clone(), &ctx).await.is_err());
        req.params["confirm"] = json!(true);
        core.replies.lock().unwrap().clear();
        assert!(engine.run(req.clone(), &ctx).await.is_err());
        assert!(audio.exists() && meta.exists());
        core.replies
            .lock()
            .unwrap()
            .insert("server.fetch_catalog".into(), Outcome::Ok(json!(hash)));
        assert_eq!(engine.run(req, &ctx).await.unwrap()["removed"], true);
        assert!(!audio.exists() && !meta.exists());
    }
}
