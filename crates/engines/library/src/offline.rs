//! Explicit offline copies. Ordinary streaming never creates a file here.
mod blocks;
use super::*;
use sha2::{Digest, Sha256};
use std::{fs, io::Write, time::Instant};

const CHUNK: u64 = 256 * 1024;
const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
fn base(ctx: &Ctx) -> PathBuf {
    ctx.data_dir().join("downloads")
}
fn path(ctx: &Ctx, id: &str) -> PathBuf {
    base(ctx).join(format!("{:x}", Sha256::digest(id.as_bytes())))
}
fn valid(path: &Path, size: u64) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == size)
}
#[derive(Default)]
pub(super) struct Offline {
    batch: Option<Batch>,
    pub saved: BTreeMap<String, CatalogTrack>,
    job: Option<(String, tokio::task::JoinHandle<()>)>,
}
impl Offline {
    pub fn load(ctx: &Ctx) -> Self {
        let mut cache = Self::default();
        for entry in fs::read_dir(base(ctx)).into_iter().flatten().flatten() {
            let f = entry.path();
            if f.extension().is_none_or(|ext| ext != "json")
                || !entry.file_type().is_ok_and(|t| t.is_file())
            {
                continue;
            }
            let Some(track) = fs::read(&f)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<CatalogTrack>(&bytes).ok())
            else {
                continue;
            };
            let audio = path(ctx, &track.id);
            if audio.with_extension("json") == f && valid(&audio, track.size) {
                cache.saved.insert(track.id.clone(), track);
            }
        }
        cache
    }
    pub(super) fn saved_path(&self, ctx: &Ctx, id: &str) -> Option<PathBuf> {
        let file = path(ctx, id);
        let track = self.saved.get(id)?;
        valid(&file, track.size).then_some(file)
    }
    pub fn stop(&mut self) {
        if let Some((_, task)) = self.job.take() {
            task.abort()
        }
    }
}
impl Drop for Offline {
    fn drop(&mut self) {
        self.stop()
    }
}
impl LibraryEngine {
    pub(super) fn offline(&mut self, req: &Request, ctx: &Ctx) -> Result<Value, ApiError> {
        if req.method == "download_playlist" && matches!(req.origin, Origin::LocalUi) {
            return self.start_batch(ctx, &req.params);
        }
        let cache = &mut self.offline;
        if req.method == "downloads" {
            return Ok(
                json!({"ids":cache.saved.keys().collect::<Vec<_>>(),"batch":cache.batch,"active":cache.job.as_ref().map(|(id,_)|id)}),
            );
        }
        let id = req.params["id"].as_str().ok_or_else(bad)?;
        let file = path(ctx, id);
        match req.method.as_str() {
            "download_batch_resolved" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="library") =>
            {
                let b = cache
                    .batch
                    .as_mut()
                    .filter(|b| b.playlist_id == id && b.state == "resolving")
                    .ok_or_else(bad)?;
                cache.job.take();
                if req.params["songs"].is_array() {
                    b.pending = parse(req.params["songs"].clone())?;
                    b.total = b.pending.len();
                    b.state = "downloading";
                    self.advance_batch(ctx);
                } else {
                    b.state = "failed";
                    b.report(ctx);
                }
                Ok(Value::Null)
            }
            "download_path" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="player") =>
            {
                // On startup the player can resume before Server attaches a catalog.
                // A persisted mirror must reattach the authorized profile first.
                // Keep pre-mirror downloads working when no checkpoint exists.
                let blocked = self.generation == 0
                    && id
                        .strip_prefix("server:")
                        .and_then(|s| s.split_once(':'))
                        .is_some_and(|(source, _)| {
                            source.len() != 64
                                || !source.bytes().all(|b| b.is_ascii_hexdigit())
                                || ctx
                                    .data_dir()
                                    .join(format!("catalog-{source}.delta.sqlite3"))
                                    .try_exists()
                                    .unwrap_or(true)
                                || ctx
                                    .data_dir()
                                    .join(format!("catalog-{source}.blocked"))
                                    .try_exists()
                                    .unwrap_or(true)
                        });
                if blocked
                    || self.catalog_denied
                    || (self.generation > 0 && self.paired.track(id).is_none())
                {
                    return Err(ratings::denied());
                }
                Ok(json!(cache.saved_path(ctx, id)))
            }
            "download_finished" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="library") =>
            {
                if cache.job.as_ref().is_none_or(|(active, _)| active != id) {
                    return Err(bad());
                }
                cache.job.take();
                let done = req.params["ok"] == true;
                if done {
                    let track: CatalogTrack = parse(req.params["track"].clone())?;
                    cache.saved.insert(id.to_owned(), track);
                    self.paired.saved.insert(id.to_owned());
                    ctx.announce(
                        "library.changed",
                        json!({"added":[],"removed":[],"changed":[id]}),
                    );
                }
                let size = &req.params["track"]["size"];
                ctx.announce("library.download",json!({"id":id,"state":if done {"done"}else{"failed"},"size":size,"got":if done{size.clone()}else{json!(0)}}));
                if let Some(batch) = cache.batch.as_mut()
                    && batch.state == "downloading"
                {
                    if done {
                        batch.saved += 1
                    } else {
                        batch.failed += 1
                    }
                    self.advance_batch(ctx);
                }
                Ok(Value::Null)
            }
            "remove_download" => {
                if cache.job.as_ref().is_some_and(|(active, _)| active == id)
                    || cache
                        .batch
                        .as_ref()
                        .is_some_and(|b| b.pending.iter().any(|s| s == id))
                {
                    return Err(ApiError::new(
                        ErrorCode::Busy,
                        "Wait for this download to finish.",
                    ));
                }
                for p in [
                    &file,
                    &file.with_extension("json"),
                    &file.with_extension("part"),
                    &file.with_extension("blocks"),
                ] {
                    if let Err(e) = fs::remove_file(p)
                        && e.kind() != std::io::ErrorKind::NotFound
                    {
                        return Err(failed());
                    }
                }
                self.paired.saved.remove(id);
                let removed = cache.saved.remove(id).is_some();
                if removed {
                    ctx.announce(
                        "library.changed",
                        json!({"added":[],"removed":[],"changed":[id]}),
                    );
                }
                Ok(json!({"removed":removed}))
            }
            "download" => {
                let track = self.paired.track(id).ok_or_else(missing)?;
                if !(1..=MAX_FILE).contains(&track.size) {
                    return Err(bad());
                }
                if cache.saved.contains_key(id) && valid(&file, track.size) {
                    return Ok(json!({"state":"done"}));
                }
                if let Some((active, job)) = &cache.job
                    && !job.is_finished()
                {
                    if active == id {
                        return Ok(json!({"state":"downloading"}));
                    }
                    return Err(ApiError::new(
                        ErrorCode::Busy,
                        "Another song is downloading.",
                    ));
                }
                let ctx = ctx.clone();
                let track = json!(track);
                cache.job = Some((
                    id.to_owned(),
                    tokio::spawn(async move {
                        let id = track["id"].as_str().unwrap();
                        let ok = transfer(&ctx, id, track["size"].as_u64().unwrap(), &track)
                            .await
                            .is_ok();
                        ctx.ask(
                            "library",
                            "download_finished",
                            json!({"id":id,"ok":ok,"track":track}),
                        )
                        .await;
                    }),
                ));
                Ok(json!({"state":"downloading"}))
            }
            _ => Err(ApiError::new(
                ErrorCode::Denied,
                "This operation is private.",
            )),
        }
    }
}

#[derive(serde::Serialize, Default)]
struct Batch {
    playlist_id: String,
    state: &'static str,
    total: usize,
    saved: usize,
    reused: usize,
    skipped: usize,
    failed: usize,
    #[serde(skip)]
    pending: std::collections::VecDeque<String>,
}
impl Batch {
    fn report(&self, c: &Ctx) {
        c.announce("library.playlist_download", self);
    }
}
async fn playlist(c: &Ctx, id: &str) -> Result<Vec<String>, ApiError> {
    let mut ids = vec![];
    let mut expected = None;
    loop {
        let Outcome::Ok(mut p) = c
            .ask(
                "playlists",
                "get",
                json!({"id":id,"offset":ids.len(),"limit":256}),
            )
            .await
        else {
            return Err(failed());
        };
        let total: usize = parse(p["total"].take())?;
        let mut page: Vec<String> = parse(p["song_ids"].take())?;
        if total > 10000
            || expected.is_some_and(|v| v != total)
            || page.len() > 256
            || ids.len() + page.len() > total
            || (total > 0 && page.is_empty())
            || page.iter().any(|v| v.len() > 512 || v.is_empty())
        {
            return Err(bad());
        }
        ids.append(&mut page);
        expected = Some(total);
        if ids.len() == total {
            break;
        }
    }
    let mut seen = std::collections::HashSet::new();
    ids.retain(|v| seen.insert(v.clone()));
    Ok(ids)
}
impl LibraryEngine {
    fn start_batch(&mut self, c: &Ctx, p: &Value) -> Result<Value, ApiError> {
        let id = p["playlist_id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 512)
            .ok_or_else(bad)?
            .to_string();
        if self.offline.job.is_some() {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Another download is in progress.",
            ));
        }
        let batch = Batch {
            playlist_id: id.clone(),
            state: "resolving",
            ..Default::default()
        };
        let reply = json!(batch);
        batch.report(c);
        self.offline.batch = Some(batch);
        // A smart playlist may call back into Library, so release our inbox
        // before requesting any playlist data.
        let ctx = c.clone();
        self.offline.job = Some((
            id.clone(),
            tokio::spawn(async move {
                let songs = playlist(&ctx, &id).await.ok();
                ctx.ask(
                    "library",
                    "download_batch_resolved",
                    json!({"id":id,"songs":songs}),
                )
                .await;
            }),
        ));
        Ok(reply)
    }
    fn advance_batch(&mut self, ctx: &Ctx) {
        let Some(mut batch) = self.offline.batch.take() else {
            return;
        };
        if batch.state == "downloading" {
            while let Some(id) = batch.pending.pop_front() {
                if !id.starts_with("server:") {
                    batch.skipped += 1;
                    continue;
                }
                let req = Request {
                    id: 0,
                    engine: "library".parse().unwrap(),
                    method: "download".into(),
                    params: json!({"id":id}),
                    origin: Origin::Engine {
                        engine: "library".parse().unwrap(),
                    },
                };
                match self.offline(&req, ctx) {
                    Ok(v) if v["state"] == "downloading" => break,
                    Ok(_) => batch.reused += 1,
                    Err(_) => batch.failed += 1,
                }
            }
            if self.offline.job.is_none() {
                batch.state = if batch.failed == 0 {
                    "done"
                } else if batch.failed + batch.skipped == batch.total {
                    "failed"
                } else {
                    "partial"
                };
            }
        }
        batch.report(ctx);
        self.offline.batch = Some(batch);
    }
}

async fn transfer(ctx: &Ctx, id: &str, size: u64, track: &Value) -> Result<(), ApiError> {
    let (source, raw) = id
        .strip_prefix("server:")
        .and_then(|s| s.split_once(':'))
        .ok_or_else(bad)?;
    let Outcome::Ok(Value::String(hash)) = ctx
        .ask(
            "server",
            "fetch_catalog",
            json!({"source":source,"hash_id":raw}),
        )
        .await
    else {
        return Err(failed());
    };
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(failed());
    }
    fs::create_dir_all(base(ctx)).map_err(|_| failed())?;
    let audio = path(ctx, id);
    let part = audio.with_extension("part");
    let check = audio.clone();
    let sha = hash.clone();
    let mut pieces = tokio::task::spawn_blocking(move || blocks::Blocks::load(&check, size, &sha))
        .await
        .map_err(|_| failed())??;
    let mut got = pieces.reused;
    let mut last = None;
    for offset in std::mem::take(&mut pieces.missing) {
        if last.is_none_or(|t: Instant| t.elapsed().as_millis() >= 500) {
            ctx.announce(
                "library.download",
                json!({"id":id,"state":"downloading","size":size,"got":got}),
            );
            last = Some(Instant::now());
        }
        let Outcome::Ok(v) = ctx
            .ask(
                "player",
                "download_chunk",
                json!({"source":source,"id":raw,"offset":offset}),
            )
            .await
        else {
            return Err(failed());
        };
        if v["offset"] != offset || v["length"] != size {
            return Err(failed());
        }
        let encoded = v["data"]
            .as_str()
            .filter(|s| s.len() <= CHUNK.div_ceil(3) as usize * 4)
            .ok_or_else(failed)?;
        let bytes = STANDARD.decode(encoded).map_err(|_| failed())?;
        if bytes.len() as u64 != (size - offset).min(CHUNK) {
            return Err(failed());
        }
        pieces.save(offset, &bytes)?;
        got += bytes.len() as u64;
    }
    pieces.finish()?;
    let check = part.clone();
    if tokio::task::spawn_blocking(move || paired::file_hash(&check))
        .await
        .map_err(|_| failed())?
        .as_deref()
        != Some(hash.as_str())
    {
        let _ = fs::remove_file(audio.with_extension("blocks"));
        let _ = fs::remove_file(part);
        return Err(failed());
    }
    let mut metadata = tempfile::NamedTempFile::new_in(base(ctx)).map_err(|_| failed())?;
    serde_json::to_writer(&mut metadata, track).map_err(|_| failed())?;
    metadata
        .persist(audio.with_extension("json"))
        .map_err(|_| failed())?;
    fs::rename(part, &audio).map_err(|_| failed())?;
    let _ = fs::remove_file(audio.with_extension("blocks"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn playlist_resolves_through_core_and_continues_past_missing_items() {
        let root = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("library".parse().unwrap(), root.path().into());
        let source = "b".repeat(64);
        let id = format!("server:{source}:fixture");
        let page = json!({"revision":"fixture","total":1,"songs":[{"id":"fixture","size":4,"title":"Synthetic"}]});
        fs::write(
            root.path().join(format!("catalog-{source}.json")),
            page.to_string(),
        )
        .unwrap();
        let mut e = LibraryEngine {
            paired: paired::Paired::load(ctx.data_dir(), source, "Test".into()).unwrap(),
            ..Default::default()
        };
        core.replies.lock().unwrap().extend([
            (
                "playlists.get".into(),
                Outcome::Ok(json!({"total":4,"song_ids":["local","server:missing:x",id,id]})),
            ),
            (
                "server.fetch_catalog".into(),
                Outcome::Ok(json!(format!("{:x}", Sha256::digest(b"RIFF")))),
            ),
            (
                "player.download_chunk".into(),
                Outcome::Ok(json!({"length":4,"offset":0,"data":STANDARD.encode(b"RIFF")})),
            ),
        ]);
        let mut req = Request {
            id: 1,
            engine: "library".parse().unwrap(),
            method: "download_playlist".into(),
            params: json!({"playlist_id":"list"}),
            origin: Origin::LocalUi,
        };
        let ticket = e.run(req.clone(), &ctx).await.unwrap();
        assert_eq!(ticket["state"], "resolving");
        for method in ["download_batch_resolved", "download_finished"] {
            tokio::time::timeout(std::time::Duration::from_secs(30), async {
                loop {
                    if core
                        .calls
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|r| r.method == method)
                    {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            let callback = core
                .calls
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.method == method)
                .unwrap()
                .clone();
            e.run(callback, &ctx).await.unwrap();
        }
        req.method = "downloads".into();
        let state = e.run(req, &ctx).await.unwrap();
        assert_eq!(
            state["batch"],
            json!({"playlist_id":"list","state":"partial","total":3,"saved":1,"reused":0,"skipped":1,"failed":1})
        );
        assert_eq!(state["ids"], json!([id]));
        assert_eq!(fs::read(path(&ctx, &id)).unwrap(), b"RIFF");
        assert_eq!(
            core.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.method == "download_chunk")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn verified_copy_resumes_and_reopens_without_server() {
        let tmp = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("library".parse().unwrap(), tmp.path().into());
        let source = "c".repeat(64);
        let id = format!("server:{source}:../fixture");
        let raw = vec![17u8; CHUNK as usize + 8];
        let track = json!({"id":id,"size":raw.len(),"title":"Test"});
        let audio = path(&ctx, &id);
        fs::create_dir_all(base(&ctx)).unwrap();
        fs::write(audio.with_extension("part"), &raw[..CHUNK as usize]).unwrap();
        core.replies.lock().unwrap().insert(
            "server.fetch_catalog".into(),
            Outcome::Ok(json!(format!("{:x}", Sha256::digest(&raw)))),
        );
        assert!(transfer(&ctx, &id, raw.len() as u64, &track).await.is_err());
        assert!(!audio.exists());
        core.replies.lock().unwrap().insert("player.download_chunk".into(),Outcome::Ok(json!({"offset":CHUNK,"length":raw.len(),"data":STANDARD.encode(&raw[CHUNK as usize..])})));
        transfer(&ctx, &id, raw.len() as u64, &track).await.unwrap();
        assert_eq!(fs::read(&audio).unwrap(), raw);
        assert!(audio.starts_with(base(&ctx)));
        assert_eq!(
            core.calls.lock().unwrap().last().unwrap().params["offset"],
            CHUNK
        );
        core.replies.lock().unwrap().clear();
        let mut e = LibraryEngine {
            offline: Offline::load(&ctx),
            ..Default::default()
        };
        let mut req = Request {
            id: 1,
            engine: "library".parse().unwrap(),
            method: "download_path".into(),
            params: json!({"id":id}),
            origin: Origin::LocalUi,
        };
        assert!(e.run(req.clone(), &ctx).await.is_err());
        req.origin = Origin::Engine {
            engine: "player".parse().unwrap(),
        };
        assert_eq!(e.run(req.clone(), &ctx).await.unwrap(), json!(audio));
        let blocked = ctx.data_dir().join(format!("catalog-{source}.blocked"));
        fs::write(&blocked, []).unwrap();
        assert_eq!(
            e.run(req.clone(), &ctx).await.unwrap_err().code,
            ErrorCode::Denied
        );
        fs::remove_file(blocked).unwrap();
        let checkpoint = ctx
            .data_dir()
            .join(format!("catalog-{source}.delta.sqlite3"));
        let db = rusqlite::Connection::open(&checkpoint).unwrap();
        db.execute_batch(
            "CREATE TABLE mirror(scope TEXT); INSERT INTO mirror VALUES('former-viewer')",
        )
        .unwrap();
        drop(db);
        assert_eq!(
            e.run(req.clone(), &ctx).await.unwrap_err().code,
            ErrorCode::Denied
        );
        fs::remove_file(checkpoint).unwrap();
        let page = json!({"revision":"fixture","total":1,"songs":[{"id":"../fixture","size":raw.len(),"title":"Test"}]});
        fs::write(
            ctx.data_dir().join(format!("catalog-{source}.json")),
            page.to_string(),
        )
        .unwrap();
        e.paired = paired::Paired::load(ctx.data_dir(), source, "Office".into()).unwrap();
        e.generation = 1;
        assert_eq!(e.run(req.clone(), &ctx).await.unwrap(), json!(audio));
        req.origin = Origin::LocalUi;
        req.method = "song".into();
        assert_eq!(e.run(req.clone(), &ctx).await.unwrap()["path"], "");
        req.origin = Origin::Addon {
            id: "lab".parse().unwrap(),
        };
        assert_eq!(
            e.run(req.clone(), &ctx).await.unwrap()["path"],
            json!(audio)
        );
        for origin in [
            Origin::Addon {
                id: "dj".parse().unwrap(),
            },
            Origin::Engine {
                engine: "dj".parse().unwrap(),
            },
        ] {
            req.origin = origin;
            assert_eq!(
                e.run(req.clone(), &ctx).await.unwrap()["path"],
                json!(audio)
            );
        }
        req.origin = Origin::Addon {
            id: "other".parse().unwrap(),
        };
        assert!(e.run(req.clone(), &ctx).await.is_err());
        req.origin = Origin::LocalUi;
        req.method = "remove_download".into();
        assert_eq!(e.run(req.clone(), &ctx).await.unwrap()["removed"], true);
        assert!(!audio.exists());
        req.method = "song".into();
        req.origin = Origin::Addon {
            id: "dj".parse().unwrap(),
        };
        assert_eq!(e.run(req, &ctx).await.unwrap()["path"], "");
        assert!(Offline::load(&ctx).saved.is_empty());
    }
    #[tokio::test]
    async fn reject_corrupted_audio_before_publication() {
        let tmp = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let ctx = core.ctx("library".parse().unwrap(), tmp.path().into());
        let id = format!("server:{}:fixture", "a".repeat(64));
        core.replies.lock().unwrap().extend([
            (
                "server.fetch_catalog".into(),
                Outcome::Ok(json!("a".repeat(64))),
            ),
            (
                "player.download_chunk".into(),
                Outcome::Ok(json!({"length":4,"offset":0,"data":STANDARD.encode(b"RIFF")})),
            ),
        ]);
        assert!(
            transfer(&ctx, &id, 4, &json!({"id":id,"size":4,"title":"fixture"}))
                .await
                .is_err()
        );
        assert!(!path(&ctx, &id).exists());
        assert!(!path(&ctx, &id).with_extension("part").exists());
    }
}
