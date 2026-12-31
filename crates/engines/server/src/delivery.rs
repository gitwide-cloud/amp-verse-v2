use super::*;

#[derive(Default)]
pub(super) struct State {
    pub(super) media: transport::media::Media,
    pub(super) jellyfin: Option<jellyfin::Session>,
}

impl Server {
    pub(super) fn upload(&self, ctx: &Ctx, device: &str, p: &Value) -> Result<Value> {
        use sha2::{Digest, Sha256};
        let id = p["id"].as_str().ok_or_else(bad)?;
        let hash = p["fields"]["content_hash"]["value"]
            .as_str()
            .ok_or_else(bad)?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let name = format!("{:x}.json", Sha256::digest(format!("{device}/{id}/{hash}")));
        let dir = ctx.data_dir().join("uploads");
        std::fs::create_dir_all(&dir).map_err(|_| failed())?;
        atomic(&dir, &name, &serde_json::to_vec(p).map_err(|_| bad())?)?;
        Ok(json!(true))
    }
    pub(super) async fn read_remote(
        &mut self,
        ctx: &Ctx,
        p: Value,
        m: &str,
        caller: &str,
        origin: &Origin,
    ) -> Result<Value> {
        use sha2::{Digest, Sha256};
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        let source = format!("{:x}", Sha256::digest(peer.certificate.as_bytes()));
        if m == "stream_read" {
            if caller != "player" || p["source"] != source {
                return Err(denied());
            }
            let mut params = json!({"id":p["id"],"offset":p["offset"]});
            if p["playback"] == true {
                params["playback"] = json!(true);
                params["bytes"] = p["bytes"].clone();
                params["variant"] = p["variant"].clone();
                params["low_bandwidth"] = p["low_bandwidth"].clone();
                params["accept_opus"] = json!(p["accept_opus"] == true);
                if p["require_opus"] == true {
                    params["require_opus"] = json!(true);
                }
                params["prefetch"] = json!(p["prefetch"] == true);
            }
            let result = self.delivery(ctx, params).await;
            if let Some(scope) = self.catalog_sync.mirror.scope.as_deref() {
                return replay::finish(ctx, scope, &p, result);
            }
            return result;
        }
        if !matches!(origin, Origin::LocalUi) || (!p["source"].is_null() && p["source"] != source) {
            return Err(denied());
        }
        let offset = p["offset"].as_u64().ok_or_else(bad)?;
        let request = self.metadata_handshake(
            ctx,
            json!({"since":0,"catalog_offset":offset,"catalog_revision":p["revision"]}),
        );
        let mut page = tokio::time::timeout(std::time::Duration::from_secs(3), request)
            .await
            .map_err(|_| failed())??["catalog"]
            .take();
        if !page.is_object() {
            return Err(failed());
        }
        page["source"] = json!(source);
        Ok(page)
    }
}
pub(super) async fn stream(ctx: &Ctx, p: Value) -> Result<Value> {
    stream_for(ctx, p, Value::Null).await
}
pub(super) async fn stream_for(ctx: &Ctx, p: Value, limits: Value) -> Result<Value> {
    let id = p["id"].as_str().ok_or_else(bad)?;
    let mut song = ok(ctx
        .ask(
            "library",
            "song",
            json!({"id":id,"_limits":limits,"_stream":true}),
        )
        .await)?;
    let limit = p["bytes"].as_u64().unwrap_or(262144).clamp(16384, 262144);
    if p["playback"] != true || p["sha256"] == true {
        return stream_song(song, p, limit).await;
    }
    let offset = p["offset"].as_u64().ok_or_else(bad)?;
    song["variant"] = if offset != 0 && p["variant"].is_null() {
        json!("original")
    } else {
        p["variant"].clone()
    };
    song["low_bandwidth"] = json!(p["low_bandwidth"] == true);
    song["accept_opus"] = json!(p["accept_opus"] == true);
    song["require_opus"] = json!(p["require_opus"] == true);
    song["prefetch"] = json!(p["prefetch"] == true);
    // Only the first authorized music range carries display fields. Never forward paths.
    let label = (offset == 0 && song["title"].is_string())
        .then(|| json!({"title":song["title"],"artist":song["artist"]}));
    if p["jellyfin"] == true
        && let Some(mut ticket) = jellyfin::ticket(&ctx.settings().get()["jellyfin"], &song, offset)
    {
        if let Some(label) = label {
            ticket["track"] = label;
        }
        return Ok(ticket);
    }
    let mut selected = stream_variant::select(ctx, song).await?;
    let variant = selected["variant"].take();
    let mut reply = if variant == "original" && !cfg!(target_os = "android") {
        let dir = ctx.data_dir().join("cache/music");
        tokio::task::spawn_blocking(move || {
            let path = PathBuf::from(selected["path"].as_str().ok_or_else(failed)?);
            let mut file = std::fs::File::open(&path).map_err(|_| failed())?;
            let len = file.metadata().map_err(|_| failed())?.len();
            let mut data = vec![0; len.checked_sub(offset).ok_or_else(bad)?.min(limit) as usize];
            amp_media_cache::read(
                &dir,
                amp_media_cache::Media::Music,
                &path,
                &mut file,
                offset,
                &mut data,
            )
            .map_err(|_| failed())?;
            Ok::<_, ApiError>(json!({"data":STANDARD.encode(data),"offset":offset,"length":len}))
        })
        .await
        .map_err(|_| failed())??
    } else {
        stream_song(selected, p, limit).await?
    };
    if let Some(label) = label {
        reply["track"] = label;
    }
    reply["variant"] = variant;
    Ok(reply)
}
pub(super) async fn stream_song(song: Value, p: Value, limit: u64) -> Result<Value> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut file = tokio::fs::File::open(song["path"].as_str().ok_or_else(failed)?)
        .await
        .map_err(|_| failed())?;
    if p["sha256"] == true {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let mut block = vec![0; 64 * 1024];
        loop {
            let n = file.read(&mut block).await.map_err(|_| failed())?;
            if n == 0 {
                break;
            }
            hash.update(&block[..n]);
        }
        return Ok(json!(format!("{:x}", hash.finalize())));
    }
    let offset = p["offset"].as_u64().ok_or_else(bad)?;
    let len = file.metadata().await.map_err(|_| failed())?.len();
    if offset > len {
        return Err(bad());
    }
    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(|_| failed())?;
    let mut data = vec![0; ((len - offset).min(limit)) as usize];
    file.read_exact(&mut data).await.map_err(|_| failed())?;
    Ok(json!({"data":STANDARD.encode(data),"offset":offset,"length":len}))
}
