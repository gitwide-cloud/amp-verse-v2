use super::*;

#[derive(Default)]
pub(super) struct State {
    pub(super) host_lists: playlist_backup::HostLists,
    pub(super) uploads: music_upload::Uploads,
    pub(super) playlist_transfers: playlist_backup::Transfers,
}

impl Server {
    pub(super) async fn list_request(
        &mut self,
        ctx: &Ctx,
        p: Value,
        caller: &str,
    ) -> Result<Value> {
        if caller != "playlists" || p["from_profile"].as_str().is_none_or(str::is_empty) {
            return Err(denied());
        }
        if self.host {
            // A host editing a linked device's list must own that profile too.
            let viewer =
                (p.get("profile_edit").is_some() || p["copy_slots"] == true).then_some("host");
            return self.device_playlists(ctx, viewer, &p).await;
        }
        // Copies require a live authorization check and cannot reuse a flattened browse page.
        let mut result = if p["copy_slots"] == true
            || p.get("profile_edit").is_some()
            || (p["mirrored"] == true && !p["mirror_version"].is_string())
        {
            self.send(ctx, "device_playlists", p).await?
        } else {
            self.playlist_page(ctx, p, true).await?
        };
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        use sha2::{Digest, Sha256};
        result["source"] = json!(format!("{:x}", Sha256::digest(peer.certificate.as_bytes())));
        Ok(result)
    }
    pub(super) async fn podcast_request(
        &mut self,
        ctx: &Ctx,
        p: Value,
        caller: &str,
        origin: &Origin,
    ) -> Result<Value> {
        let m = "podcast_state";
        if caller != "podcasts" && !matches!(origin,Origin::Addon{id} if id.as_str()=="podcasts") {
            return Err(denied());
        }
        if self.host {
            return podcast_state::handle(ctx, "host", &p).await;
        }
        if p["local_only"] == true {
            if self.peer.is_none() || self.catalog_sync.mirror.scope.is_none() {
                return Err(denied());
            }
            return self
                .mirrored(ctx, m, &p)
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Profile has not synced yet."));
        }
        let writing = p.get("changes").is_some() || p.get("edits").is_some();
        let response = self.send(ctx, m, p).await?;
        if writing {
            self.refresh_metadata(ctx, false);
        }
        Ok(response)
    }
    pub(super) async fn book_request(
        &mut self,
        ctx: &Ctx,
        p: Value,
        caller: &str,
        origin: &Origin,
    ) -> Result<Value> {
        use sha2::{Digest, Sha256};
        let player = caller == "player" && p["op"] == "read";
        if !(player || matches!(origin,Origin::Addon{id} if id.as_str()=="bookshelf")) {
            return Err(denied());
        }
        if self.host && p["op"] == "device_name" {
            return Ok(
                json!({"name":self.registry()?.device_name(p["device"].as_str().ok_or_else(bad)?)?}),
            );
        }
        // The host already lists its own books locally. It has no second shelf.
        let Some(peer) = self.peer.as_ref().filter(|_| !self.host) else {
            return if p["op"] == "list" {
                Ok(Value::Null)
            } else {
                Err(denied())
            };
        };
        let source = format!("{:x}", Sha256::digest(peer.certificate.as_bytes()));
        if p["op"] != "list" && p["source"] != source {
            return Err(denied());
        }
        #[cfg(target_os = "android")]
        if !player
            && p["op"] == "read"
            && p["mobile"] != true
            && MOBILE_VAULT
                .get()
                .and_then(|f| f(json!({"wifi":true})))
                .as_deref()
                != Some("wifi")
        {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "Connect to Wi-Fi to download books.",
            ));
        }
        let mut response = self.send(ctx, "bookshelf", p.clone()).await?;
        if p["op"] == "list" {
            response["source"] = json!(source);
            response["name"] = json!(
                ctx.settings().get()["server_name"]
                    .as_str()
                    .unwrap_or("Server")
            );
        }
        Ok(response)
    }
}

impl Server {
    pub(super) async fn dj_scope_request(&mut self, ctx: &Ctx, caller: &str) -> Result<Value> {
        if !matches!(caller, "playlists" | "player") {
            return Err(denied());
        }
        if let Some(peer) = &self.peer {
            let cfg = ctx.settings().get();
            let source = &cfg["dj_source"];
            let key = dj_identity(&peer.certificate, &peer.device);
            if source["peer"] != key {
                return Err(denied());
            }
            return Ok(json!(dj_identity(
                &key,
                source["owner"].as_str().ok_or_else(denied)?
            )));
        }
        if self.host {
            let identity = profile_identity(ctx, "host", &Value::Null).await?;
            return Ok(json!(dj_identity(
                "host",
                identity["profile"].as_str().unwrap_or("local")
            )));
        }
        Ok(json!(dj_identity("unpaired", "local")))
    }
}

impl Server {
    pub(super) async fn dj_source_request(
        &mut self,
        ctx: &Ctx,
        p: Value,
        origin: Origin,
    ) -> Result<Value> {
        if matches!(&origin, Origin::Engine { engine } if engine.as_str() == "playlists") {
            if self.host || self.peer.is_none() {
                return Ok(Value::Null);
            }
            if !p["owner"].is_string()
                || !p["id"].is_string()
                || ctx.settings().get()["metadata_revoked"] == true
            {
                return Err(denied());
            }
            let scope = self.dj_scope_request(ctx, "playlists").await?;
            let mut snapshot = self.dj_sources(ctx, &p, true)?;
            if snapshot.is_object() {
                snapshot["dj_scope"] = scope;
            }
            return Ok(snapshot);
        }
        if !matches!(origin, Origin::LocalUi) {
            return Err(denied());
        }
        if let (Some(owner), Some(key), Some(start), Some(limit)) = (
            p["owner"].as_str(),
            p["id"].as_str(),
            p["offset"].as_u64().filter(|n| *n <= 100000),
            p["limit"].as_u64().filter(|n| (1..=200).contains(n)),
        ) {
            let summaries = self.dj_sources(ctx, &json!({}), false)?;
            if !summaries
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v["owner"] == owner && v["id"] == key))
            {
                return Err(denied());
            }
            let (device, id) = key.split_once(':').ok_or_else(bad)?;
            // DJ starts from the authorized local mirror without waiting for a refresh.
            let first = self
                .playlist_page(
                    ctx,
                    json!({"device":device,"id":id,"from_profile":owner,"offset":0,"limit":200}),
                    false,
                )
                .await?;
            let end = (start + limit).min(first["total"].as_u64().ok_or_else(failed)?);
            for offset in ((start / 200 * 200).max(200)..end).step_by(200) {
                self.playlist_page(ctx, json!({"device":device,"id":id,"from_profile":owner,"offset":offset,"limit":200}), false).await?;
            }
        }
        self.dj_sources(ctx, &p, false)
    }
}
