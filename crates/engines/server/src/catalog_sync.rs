use super::*;

#[derive(Default)]
pub(super) struct State {
    pub(super) mirror: metadata::Mirror,
    pub(super) catalog_generation: std::sync::Arc<()>,
}

impl Server {
    pub(super) fn attach_catalog(&mut self, ctx: &Ctx, resume: bool) {
        let settings = ctx.settings().get();
        let scope = self
            .peer
            .as_ref()
            .filter(|_| !self.host && settings["metadata_revoked"] != true)
            .map(|peer| {
                let pair = dj_identity(&peer.certificate, &peer.device);
                dj_identity(
                    &pair,
                    settings["catalog_epoch"].as_str().unwrap_or_default(),
                )
            });
        // Invalidate startup retries on a new pairing, disconnect or role change.
        self.catalog_sync.catalog_generation = std::sync::Arc::new(());
        if !resume || scope.is_none() {
            let _ = replay::clear(&ctx.data_dir());
        }
        let changed_scope = self.catalog_sync.mirror.scope != scope;
        self.catalog_sync.mirror.scope = scope.clone();
        if (!resume && changed_scope) || (!self.host && scope.is_none()) {
            self.delivery.jellyfin = None;
            self.apply_sources(ctx, json!([]));
        }
        if !self.host {
            self.refresh_metadata(ctx, !resume || scope.is_none());
        }
        let generation = std::sync::Arc::downgrade(&self.catalog_sync.catalog_generation);
        let params = if self.host {
            json!({"host":discovery::name(ctx)})
        } else if scope.is_some() {
            json!({"name":settings["server_name"].as_str().unwrap_or("Server"),"scope":scope,"resume":resume})
        } else {
            json!({})
        };
        let ctx = ctx.clone();
        tokio::spawn(async move {
            for delay in [0, 100, 500, 1500, 5000, 15000] {
                if delay > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                if generation.upgrade().is_none() {
                    break;
                }
                match ctx.ask("library", "attach_catalog", &params).await {
                    Outcome::Error(e)
                        if matches!(e.code, ErrorCode::NotInstalled | ErrorCode::Busy) =>
                    {
                        continue;
                    }
                    _ => break,
                }
            }
        });
    }
    pub(super) async fn library_request(&mut self, ctx: &Ctx, p: Value, m: &str) -> Result<Value> {
        use sha2::{Digest, Sha256};
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        let source = format!("{:x}", Sha256::digest(peer.certificate.as_bytes()));
        if m == "catalog_source" {
            if p["with_scope"] == true {
                let scope = self
                    .catalog_sync
                    .mirror
                    .scope
                    .as_deref()
                    .ok_or_else(denied)?;
                return Ok(json!({"source":source,"scope":scope}));
            }
            return Ok(json!(source));
        }
        if p["source"] != source {
            return Err(denied());
        }
        if matches!(m, "upload_song" | "backup_playlists" | "backup_audio") {
            #[cfg(target_os = "android")]
            if MOBILE_VAULT
                .get()
                .and_then(|f| f(json!({"wifi":true})))
                .as_deref()
                != Some("wifi")
            {
                return Err(denied());
            }
            if m == "backup_playlists" {
                return self.send_playlists(ctx, &source).await;
            }
            if m == "backup_audio" {
                return self.backup_audio(ctx, &p).await;
            }
            return self
                .upload_checked(
                    ctx,
                    UploadSong {
                        id: p["id"].as_str().ok_or_else(bad)?.to_owned(),
                    },
                    Some(p["sha256"].as_str().ok_or_else(bad)?),
                )
                .await;
        }
        if m == "upload_result" {
            let song_id = p["song_id"].as_str().ok_or_else(bad)?;
            let fields = self
                .send(
                    ctx,
                    "genius_request",
                    json!({"method":"result","params":{"id":song_id}}),
                )
                .await?;
            return Ok(json!({"song_id":song_id,"source":source,"fields":fields}));
        }
        if let Some(id) = p["hash_id"].as_str() {
            return self
                .send(ctx, "stream", json!({"id":id,"sha256":true}))
                .await;
        }
        let params: Sync = parse(p)?;
        let offset = params.catalog_offset.ok_or_else(bad)?;
        let mut reply=self.metadata_handshake(ctx,json!({"since":0,"catalog_offset":offset,"catalog_revision":params.catalog_revision,"catalog_digest":params.catalog_digest})).await?;
        Ok(reply["catalog"].take())
    }
}
pub(super) async fn sync_page(ctx: &Ctx, params: Sync) -> Result<Value> {
    sync_for(ctx, params, Value::Null).await
}
pub(super) fn dj_identity(source: &str, owner: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(json!([source, owner]).to_string()))
}
pub(super) async fn sync_device(ctx: &Ctx, params: Sync, device: &str) -> Result<Value> {
    let identity = profile_identity(ctx, device, &Value::Null).await?;
    let first = params.catalog_offset.unwrap_or(0) == 0;
    let manual = params.catalog_offset.is_none();
    let (page, sources) = tokio::join!(
        sync_for(ctx, params, identity["limits"].clone()),
        metadata::export_sources(ctx, first, manual)
    );
    let mut page = page?;
    if first {
        page["hitlist"] = hitlist::published(ctx);
    }
    if let Some(sources) = sources {
        page["source_schema"] = json!(1);
        page["downloader_sources"] = sources;
    }
    page["metadata_policy"] = json!(dj_identity(
        device,
        &json!([identity["profile"], identity["limits"]]).to_string()
    ));
    page["dj_owner"] = json!(dj_identity(
        device,
        identity["profile"].as_str().unwrap_or("unlinked")
    ));
    Ok(page)
}
async fn sync_for(ctx: &Ctx, params: Sync, limits: Value) -> Result<Value> {
    let mut result =
        json!({"since":params.since,"time":now(),"remote":ctx.settings().get()["remote"]});
    if result["remote"]["mode"] == "iroh" {
        result["remote"]["iroh_id"] = json!(transport::iroh_link::local_id(ctx));
    }
    if let Some(offset) = params.catalog_offset {
        // Keep a typed allowlist at the network boundary too.
        let mut query = json!({"offset":offset,"revision":params.catalog_revision,"digest":params.catalog_digest});
        if !limits.is_null() {
            query["_limits"] = limits;
        }
        let rows = ok(ctx.ask("library", "share_catalog", query).await)?;
        let page: CatalogPage = serde_json::from_value(rows).map_err(|_| failed())?;
        result["catalog"] = json!(page);
    }
    Ok(result)
}
