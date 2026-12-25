//! Explicit offline copies. Ordinary streaming never creates a file here.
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
        let cache = &mut self.offline;
        if req.method == "downloads" {
            return Ok(
                json!({"ids":cache.saved.keys().collect::<Vec<_>>(),"active":cache.job.as_ref().map(|(id,_)|id)}),
            );
        }
        let id = req.params["id"].as_str().ok_or_else(bad)?;
        let file = path(ctx, id);
        match req.method.as_str() {
            "download_path" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="player") => {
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
                Ok(Value::Null)
            }
            "remove_download" => {
                if cache.job.as_ref().is_some_and(|(active, _)| active == id) {
                    return Err(ApiError::new(
                        ErrorCode::Busy,
                        "Wait for this download to finish.",
                    ));
                }
                for p in [
                    &file,
                    &file.with_extension("json"),
                    &file.with_extension("part"),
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
    let mut file = match fs::File::create_new(&part) {
        Ok(f) => f,
        Err(e)
            if e.kind() == std::io::ErrorKind::AlreadyExists
                && fs::symlink_metadata(&part).is_ok_and(|m| m.is_file()) =>
        {
            fs::OpenOptions::new()
                .append(true)
                .open(&part)
                .map_err(|_| failed())?
        }
        Err(_) => return Err(failed()),
    };
    let mut got = file.metadata().map_err(|_| failed())?.len();
    if got > size {
        file.set_len(0).map_err(|_| failed())?;
        got = 0;
    }
    let mut last = None;
    while got < size {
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
                json!({"source":source,"id":raw,"offset":got}),
            )
            .await
        else {
            return Err(failed());
        };
        if v["offset"] != got || v["length"] != size {
            return Err(failed());
        }
        let encoded = v["data"]
            .as_str()
            .filter(|s| s.len() <= CHUNK.div_ceil(3) as usize * 4)
            .ok_or_else(failed)?;
        let bytes = STANDARD.decode(encoded).map_err(|_| failed())?;
        if bytes.len() as u64 != (size - got).min(CHUNK) {
            return Err(failed());
        }
        file.write_all(&bytes).map_err(|_| failed())?;
        got += bytes.len() as u64;
    }
    file.sync_all().map_err(|_| failed())?;
    drop(file);
    let check = part.clone();
    if tokio::task::spawn_blocking(move || paired::file_hash(&check))
        .await
        .map_err(|_| failed())?
        .as_deref()
        != Some(hash.as_str())
    {
        let _ = fs::remove_file(part);
        return Err(failed());
    }
    let mut metadata = tempfile::NamedTempFile::new_in(base(ctx)).map_err(|_| failed())?;
    serde_json::to_writer(&mut metadata, track).map_err(|_| failed())?;
    metadata
        .persist(audio.with_extension("json"))
        .map_err(|_| failed())?;
    fs::rename(part, audio).map_err(|_| failed())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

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
        req.origin = Origin::LocalUi;
        let page = json!({"revision":"fixture","total":1,"songs":[{"id":"../fixture","size":raw.len(),"title":"Test"}]});
        fs::write(
            ctx.data_dir().join(format!("catalog-{source}.json")),
            page.to_string(),
        )
        .unwrap();
        e.paired = paired::Paired::load(ctx.data_dir(), source, "Office".into()).unwrap();
        req.method = "song".into();
        assert_eq!(e.run(req.clone(), &ctx).await.unwrap()["path"], "");
        req.origin = Origin::Addon {
            id: "lab".parse().unwrap(),
        };
        assert_eq!(
            e.run(req.clone(), &ctx).await.unwrap()["path"],
            json!(audio)
        );
        req.origin = Origin::Addon {
            id: "other".parse().unwrap(),
        };
        assert!(e.run(req.clone(), &ctx).await.is_err());
        req.origin = Origin::LocalUi;
        req.method = "remove_download".into();
        assert_eq!(e.run(req, &ctx).await.unwrap()["removed"], true);
        assert!(!audio.exists());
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
