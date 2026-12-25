//! Permanent song copies are deliberately separate from Genius' transient input.
pub(super) mod blocks;
use super::*;
use rusqlite::{Connection as Database, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs, io,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const CHUNK: usize = 256 * 1024;
const MAX: u64 = 256 * 1024 * 1024;
const CAP: u64 = 10 * 1024 * 1024 * 1024;
fn valid_ext(ext: &str) -> bool {
    matches!(ext, "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "opus")
}
fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}
fn file_name(id: &str, ext: &str, title: &str) -> Result<String> {
    if !digest(id) || !valid_ext(ext) {
        return Err(bad());
    }
    let label: String = title
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .take(40)
        .collect();
    Ok(format!("{id}-{label}.{ext}"))
}
fn folder(ctx: &Ctx) -> Result<PathBuf> {
    let dir = ctx.data_dir().join("received-music");
    fs::create_dir_all(&dir).map_err(|_| failed())?;
    if !dir.symlink_metadata().map_err(|_| failed())?.is_dir()
        || dir.canonicalize().map_err(|_| failed())?
            != ctx
                .data_dir()
                .canonicalize()
                .map_err(|_| failed())?
                .join("received-music")
    {
        return Err(denied());
    }
    Ok(dir)
}
#[cfg(not(target_os = "android"))]
pub(super) fn partner_bytes(ctx: &Ctx, id: &str) -> Result<u64> {
    db(ctx)?
        .query_row(
            "SELECT COALESCE(SUM(size),0) FROM uploads WHERE device=?",
            [format!("partner:{id}")],
            |r| r.get(0),
        )
        .map_err(|_| failed())
}
fn db(ctx: &Ctx) -> Result<Database> {
    let conn = Database::open(ctx.data_dir().join("uploads.sqlite3")).map_err(|_| failed())?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS uploads (
        id TEXT PRIMARY KEY, song TEXT NOT NULL, title TEXT NOT NULL, ext TEXT NOT NULL,
        size INTEGER NOT NULL, device TEXT NOT NULL, name TEXT NOT NULL, uploaded INTEGER NOT NULL
    );CREATE INDEX IF NOT EXISTS uploaded_songs ON uploads(device,song);",
    )
    .map_err(|_| failed())?;
    Ok(conn)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Chunk {
    offset: u64,
    total: u64,
    ext: String,
    title: String,
    data: String,
    sha256: Option<String>,
    transfer: Option<String>,
}
struct Pending {
    file: NamedTempFile,
    transfer: String,
    last: Instant,
    title: String,
    ext: String,
    total: u64,
    written: u64,
    hash: Sha256,
}
#[derive(Default)]
pub(super) struct Uploads(HashMap<String, Pending>);
fn busy() -> ApiError {
    ApiError::new(ErrorCode::Busy, "The server upload limit has been reached.")
}
impl Uploads {
    pub(super) fn cancel(&mut self, device: &str) {
        self.0.remove(device);
    }
    pub(super) async fn receive(
        &mut self,
        ctx: &Ctx,
        device: &str,
        name: &str,
        params: Value,
    ) -> Result<Value> {
        let part: Chunk = parse(params)?;
        if !valid_ext(&part.ext)
            || part.title.is_empty()
            || part.title.len() > 256
            || part.title.chars().any(char::is_control)
            || !(1..=MAX).contains(&part.total)
            || part.offset >= part.total
            || part.data.len() > CHUNK.div_ceil(3) * 4
        {
            return Err(bad());
        }
        let data = STANDARD.decode(part.data).map_err(|_| bad())?;
        let length = (part.total - part.offset).min(CHUNK as u64);
        let final_part = part.offset + length == part.total;
        if data.len() as u64 != length || final_part != part.sha256.is_some() {
            return Err(bad());
        }
        // Only the current authenticated pull owns this staging file. Pausing
        // the job or waiting for a schedule must not expire its verified prefix.
        // Client uploads keep the original idle timeout.
        self.0.retain(|owner, p| {
            p.last.elapsed() < Duration::from_secs(180)
                || (owner == device
                    && device.starts_with("partner:")
                    && part.transfer.as_ref() == Some(&p.transfer))
        });
        if part.offset == 0 {
            if part.transfer.is_some() {
                return Err(bad());
            }
            if self.0.len() >= 8 && !self.0.contains_key(device) {
                return Err(busy());
            }
            let used: u64 = db(ctx)?
                .query_row("SELECT COALESCE(SUM(size),0) FROM uploads", [], |r| {
                    r.get(0)
                })
                .map_err(|_| failed())?;
            let pending = self
                .0
                .iter()
                .filter(|(id, _)| id.as_str() != device)
                .map(|(_, p)| p.total)
                .sum::<u64>();
            if used.saturating_add(pending + part.total) > CAP {
                return Err(busy());
            }
            self.0.insert(
                device.to_owned(),
                Pending {
                    file: NamedTempFile::new_in(ctx.data_dir()).map_err(|_| failed())?,
                    transfer: format!("{:032x}", rand::random::<u128>()),
                    last: Instant::now(),
                    title: part.title.clone(),
                    ext: part.ext.clone(),
                    total: part.total,
                    written: 0,
                    hash: Sha256::new(),
                },
            );
        }
        let p = self.0.get_mut(device).ok_or_else(denied)?;
        if (part.offset != 0 && part.transfer.as_ref() != Some(&p.transfer))
            || part.offset != p.written
            || p.ext != part.ext
            || p.title != part.title
            || p.total != part.total
        {
            return Err(denied());
        }
        if p.file.write_all(&data).is_err() {
            self.0.remove(device);
            return Err(failed());
        }
        p.hash.update(&data);
        p.written += length;
        p.last = Instant::now();
        if !final_part {
            return Ok(json!({"transfer":p.transfer,"offset":p.written}));
        }
        let mut finished = self.0.remove(device).ok_or_else(failed)?;
        let hash = format!("{:x}", std::mem::take(&mut finished.hash).finalize());
        if part.sha256.as_deref() != Some(hash.as_str()) {
            return Err(bad());
        }
        commit(ctx, device, name, finished, hash).await
    }
}

async fn commit(ctx: &Ctx, device: &str, name: &str, p: Pending, id: String) -> Result<Value> {
    let ext = p.ext;
    let title = p.title;
    let size = p.total;
    let file = p.file;
    let duplicate: Option<(String, String)> = db(ctx)?
        .query_row(
            "SELECT song,device FROM uploads WHERE id=?1",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|_| failed())?;
    if let Some((song, owner)) = duplicate {
        if owner != device {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "This song is already uploaded.",
            ));
        }
        return queue(ctx, id, song).await;
    }
    let hint = ext.clone();
    let staged = tokio::task::spawn_blocking(move || {
        let mut decoded = false;
        let source = file.reopen().map_err(|_| failed())?;
        let _ = amp_pcm::source_blocks(Box::new(source), Some(&hint), 0., |block, _| {
            decoded = !block.is_empty();
            Err("probe complete".into())
        });
        if !decoded {
            return Err(ApiError::new(
                ErrorCode::BadParams,
                "The file is not playable audio.",
            ));
        }
        file.as_file().sync_all().map_err(|_| failed())?;
        Ok(file)
    })
    .await
    .map_err(|_| failed())??;
    let folder = folder(ctx)?;
    let file = file_name(&id, &ext, &title)?;
    ok(ctx
        .ask("library", "add_folder", json!({"path":folder,"scan":false}))
        .await)?;
    if let Some(peer) = device.strip_prefix("partner:")
        && ctx.settings().get()["partners"][peer]["sharing"] != "on"
    {
        return Err(denied());
    }
    let path = folder.join(&file);
    staged.persist_noclobber(&path).map_err(|_| failed())?;
    let registration = ok(ctx
        .ask(
            "library",
            "register_upload",
            json!({"file":file,"title":title}),
        )
        .await)
    .and_then(|value| value["id"].as_str().map(str::to_owned).ok_or_else(failed));
    let song = match registration {
        Ok(song) => song,
        Err(e) => {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
    };
    let saved=db(ctx).and_then(|conn|conn.execute("INSERT INTO uploads(id,song,title,ext,size,device,name,uploaded) VALUES(?,?,?,?,?,?,?,?)",
        params![id,song,title,ext,size,device,name,now()]).map_err(|_|failed()));
    if saved.is_err() {
        let _ = fs::remove_file(path);
        let _ = ctx
            .ask("library", "forget_upload", json!({"file":file}))
            .await;
        return Err(failed());
    }
    queue(ctx, id, song).await
}
async fn queue(ctx: &Ctx, id: String, song_id: String) -> Result<Value> {
    let analysis_queued = matches!(
        ctx.ask(
            "genius",
            "analyze",
            json!({"ids":[song_id],"priority":"normal"})
        )
        .await,
        Outcome::Ok(_)
    );
    Ok(json!(UploadReceipt {
        id,
        song_id,
        analysis_queued
    }))
}

pub(super) fn owned(ctx: &Ctx, device: &str, id: &Value) -> Result<bool> {
    let Some(song) = id.as_str() else {
        return Ok(false);
    };
    db(ctx)?
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM uploads WHERE device=?1 AND song=?2)",
            params![device, song],
            |r| r.get(0),
        )
        .map_err(|_| failed())
}
pub(super) fn list(ctx: &Ctx, page: UploadPage) -> Result<Value> {
    let db = db(ctx)?;
    let mut query=db.prepare("SELECT id,song,title,size,device,name,uploaded FROM uploads ORDER BY uploaded DESC,id LIMIT ?1 OFFSET ?2").map_err(|_|failed())?;
    let rows = query
        .query_map(
            params![
                page.limit.unwrap_or(100).clamp(1, 500),
                page.offset.unwrap_or_default()
            ],
            |r| {
                Ok(UploadedSong {
                    id: r.get(0)?,
                    song_id: r.get(1)?,
                    title: r.get(2)?,
                    size: r.get(3)?,
                    device: r.get(4)?,
                    name: r.get(5)?,
                    uploaded_at: r.get(6)?,
                })
            },
        )
        .map_err(|_| failed())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| failed())?;
    Ok(json!(rows))
}
pub(super) async fn delete(ctx: &Ctx, p: UploadSong) -> Result<Value> {
    if !digest(&p.id) {
        return Err(bad());
    }
    let (ext, title): (String, String) = db(ctx)?
        .query_row("SELECT ext,title FROM uploads WHERE id=?1", [&p.id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(|_| failed())?
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Upload not found."))?;
    let file = file_name(&p.id, &ext, &title)?;
    let path = folder(ctx)?.join(&file);
    let id = p.id.clone();
    let target = path.clone();
    tokio::task::spawn_blocking(move || {
        let meta = target.symlink_metadata().map_err(|_| failed())?;
        if !meta.is_file() || meta.len() > MAX {
            return Err(denied());
        }
        let mut hash = Sha256::new();
        io::copy(
            &mut fs::File::open(&target).map_err(|_| failed())?,
            &mut hash,
        )
        .map_err(|_| failed())?;
        if format!("{:x}", hash.finalize()) != id {
            return Err(denied());
        }
        Ok(())
    })
    .await
    .map_err(|_| failed())??;
    let temp = NamedTempFile::new_in(ctx.data_dir())
        .map_err(|_| failed())?
        .into_temp_path();
    fs::rename(&path, &temp).map_err(|_| failed())?;
    let removed = ok(ctx
        .ask("library", "forget_upload", json!({"file":file}))
        .await)
    .and_then(|_| {
        db(ctx)?
            .execute("DELETE FROM uploads WHERE id=?1", [&p.id])
            .map_err(|_| failed())
    });
    if let Err(e) = removed {
        let _ = temp.persist_noclobber(&path).map_err(|mut e| {
            e.path.disable_cleanup(true);
            failed()
        });
        let _ = ctx
            .ask(
                "library",
                "register_upload",
                json!({"file":file,"title":title}),
            )
            .await;
        return Err(e);
    }
    Ok(Value::Null)
}

impl Server {
    pub(super) async fn upload_song(&self, ctx: &Ctx, p: UploadSong) -> Result<Value> {
        self.upload_checked(ctx, p, None).await
    }
    pub(super) async fn upload_checked(
        &self,
        ctx: &Ctx,
        p: UploadSong,
        expected: Option<&str>,
    ) -> Result<Value> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        if self.peer.is_none() || self.key.is_none() {
            return Err(denied());
        }
        let song = ok(ctx.ask("library", "song", json!({"id":p.id})).await)?;
        let path = Path::new(song["path"].as_str().ok_or_else(bad)?);
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .ok_or_else(bad)?
            .to_ascii_lowercase();
        if !valid_ext(&ext)
            || !path.is_absolute()
            || !path.symlink_metadata().map_err(|_| bad())?.is_file()
        {
            return Err(bad());
        }
        let title: String = song["title"]
            .as_str()
            .unwrap_or("Song")
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect();
        let mut file = tokio::fs::File::open(path).await.map_err(|_| failed())?;
        let total = file.metadata().await.map_err(|_| failed())?.len();
        if !(1..=MAX).contains(&total) {
            return Err(bad());
        }
        if let Some(expected) = expected {
            let folder = ctx
                .data_dir()
                .parent()
                .ok_or_else(bad)?
                .join("library/inbox");
            if !digest(expected)
                || path.parent() != Some(folder.canonicalize().map_err(|_| bad())?.as_path())
            {
                return Err(denied());
            }
            let mut hash = Sha256::new();
            let mut buf = vec![0; CHUNK];
            loop {
                let n = file.read(&mut buf).await.map_err(|_| failed())?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
            }
            if format!("{:x}", hash.finalize()) != expected {
                return Err(denied());
            }
            file.rewind().await.map_err(|_| failed())?;
        }
        let mut hash = Sha256::new();
        let mut transfer = Value::Null;
        let mut offset = 0;
        let mut block = vec![0; CHUNK];
        loop {
            let n = (total - offset).min(CHUNK as u64) as usize;
            file.read_exact(&mut block[..n])
                .await
                .map_err(|_| failed())?;
            hash.update(&block[..n]);
            let end = offset + n as u64;
            let digest = (end == total).then(|| format!("{:x}", hash.clone().finalize()));
            if end == total && expected.is_some() && digest.as_deref() != expected {
                return Err(denied());
            }
            let reply = self
                .send(
                    ctx,
                    "music_chunk",
                    json!({"offset":offset,"total":total,"title":title,"ext":ext,
                "transfer":transfer,"data":STANDARD.encode(&block[..n]),"sha256":digest}),
                )
                .await?;
            ctx.announce(
                "server.upload_progress",
                json!({"id":p.id,"bytes":end,"total":total}),
            );
            if end == total {
                return Ok(reply);
            }
            if reply["offset"] != end || !reply["transfer"].is_string() {
                return Err(failed());
            }
            transfer = reply["transfer"].clone();
            offset = end;
        }
    }
}

#[cfg(test)]
mod tests {
    pub(super) mod blocks;
    use super::*;
    #[tokio::test]
    async fn partner_resume_survives_long_pause_but_client_upload_expires() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), tmp.path().into());
        let block = STANDARD.encode(vec![0; CHUNK]);
        for device in ["phone", "partner:peer"] {
            let mut uploads = Uploads::default();
            let mut request =
                json!({"total":CHUNK*3,"offset":0,"title":"Test","ext":"wav","data":block});
            let first = uploads
                .receive(&ctx, device, "Test", request.clone())
                .await
                .unwrap();
            uploads.0.get_mut(device).unwrap().last -= Duration::from_secs(181);
            request["transfer"] = first["transfer"].clone();
            request["offset"] = json!(CHUNK);
            let next = uploads.receive(&ctx, device, "Test", request).await;
            assert_eq!(next.is_ok(), device == "partner:peer");
        }
    }
    #[tokio::test]
    async fn signed_chunks_bind_owner_enforce_limits_and_block_remote_deletion() {
        let profile = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_owned());
        let mut host = Server::new(true);
        host.auth = Some(auth::Auth::open(profile.path()).unwrap());
        let pair = |server: &mut Server, name: &str| {
            let key = auth::device_key().unwrap();
            let id = server
                .registry()
                .unwrap()
                .register(
                    &STANDARD.encode(key.verifying_key().as_bytes()),
                    Some(name),
                    now(),
                )
                .unwrap();
            (key, id)
        };
        let (key, id) = pair(&mut host, "Studio");
        let (other, second) = pair(&mut host, "Office");
        let sign = |method: &str, p: Value| auth::sign(&key, &id, method, p, now());
        let addr = "127.0.0.1:18791".parse().unwrap();
        let mut wav = fs::read(amp_pcm::tone().path()).unwrap();
        wav.resize(CHUNK + 100, 0);
        let hash = format!("{:x}", Sha256::digest(&wav));
        let start = json!({"offset":0,"total":wav.len(),"title":"Safe","ext":"wav","data":STANDARD.encode(&wav[..CHUNK])});
        for (field, input) in [
            ("device", json!(second)),
            ("path", json!("../escape")),
            ("ext", json!("../exe")),
            ("total", json!(MAX + 1)),
            ("offset", json!(1)),
        ] {
            let mut invalid = start.clone();
            invalid[field] = input;
            assert!(
                host.incoming(&ctx, addr, &sign("music_chunk", invalid))
                    .await
                    .is_err()
            );
        }
        let active = host
            .incoming(&ctx, addr, &sign("music_chunk", start.clone()))
            .await
            .unwrap();
        let finish = json!({"offset":CHUNK,"total":wav.len(),"title":"Safe","ext":"wav","transfer":active["transfer"],"data":STANDARD.encode(&wav[CHUNK..]),"sha256":hash});
        assert!(
            host.incoming(
                &ctx,
                addr,
                &auth::sign(&other, &second, "music_chunk", finish.clone(), now())
            )
            .await
            .is_err()
        );
        let mut wrong = finish.clone();
        wrong["sha256"] = json!("invalid");
        assert!(
            host.incoming(&ctx, addr, &sign("music_chunk", wrong))
                .await
                .is_err()
        );
        assert!(host.uploads.0.is_empty());
        let invalid = json!({"offset":0,"total":4,"title":"Safe","ext":"wav","data":STANDARD.encode(b"junk"),"sha256":format!("{:x}",Sha256::digest(b"junk"))});
        assert!(
            host.incoming(&ctx, addr, &sign("music_chunk", invalid))
                .await
                .is_err()
        );
        assert!(fake.calls.lock().unwrap().is_empty());
        {
            let mut replies = fake.replies.lock().unwrap();
            replies.insert("library.add_folder".into(), Outcome::Ok(json!({})));
            replies.insert(
                "library.register_upload".into(),
                Outcome::Ok(json!({"id":"saved"})),
            );
            replies.insert("genius.analyze".into(), Outcome::Ok(json!({"queued":1})));
        }
        let active = host
            .incoming(&ctx, addr, &sign("music_chunk", start.clone()))
            .await
            .unwrap();
        let mut final_packet = finish;
        final_packet["transfer"] = active["transfer"].clone();
        let receipt = host
            .incoming(&ctx, addr, &sign("music_chunk", final_packet.clone()))
            .await
            .unwrap();
        assert_eq!(receipt["analysis_queued"], true);
        assert_eq!(receipt["song_id"], "saved");
        let rows = list(
            &ctx,
            UploadPage {
                offset: None,
                limit: None,
            },
        )
        .unwrap();
        assert_eq!(rows[0]["name"], "Studio");
        assert_eq!(rows[0]["device"], id);
        let calls = fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.method.clone())
            .collect::<Vec<_>>();
        assert_eq!(calls, ["add_folder", "register_upload", "analyze"]);
        assert!(owned(&ctx, &id, &json!("saved")).unwrap());
        assert!(!owned(&ctx, &second, &json!("saved")).unwrap());
        host.registry().unwrap().set_role(&id, "admin").unwrap();
        for method in ["uploads", "delete_upload"] {
            assert_eq!(
                host.incoming(&ctx, addr, &sign(method, json!({"id":hash})))
                    .await
                    .unwrap_err()
                    .code,
                ErrorCode::Denied
            );
            assert!(
                host.incoming(
                    &ctx,
                    addr,
                    &sign(
                        "admin",
                        json!({"engine":"server","method":method,"params":{"id":hash}})
                    )
                )
                .await
                .is_err()
            );
        }
        let path = folder(&ctx)
            .unwrap()
            .join(file_name(&hash, "wav", "Safe").unwrap());
        assert_eq!(fs::read(&path).unwrap(), wav);
        fs::write(&path, b"replaced").unwrap();
        assert!(delete(&ctx, UploadSong { id: hash }).await.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"replaced");
        host.incoming(&ctx, addr, &sign("music_chunk", start))
            .await
            .unwrap();
        host.manage("revoke", json!({"device":id})).unwrap();
        assert!(host.uploads.0.is_empty());
        assert!(
            host.incoming(&ctx, addr, &sign("music_chunk", final_packet))
                .await
                .is_err()
        );
    }
}
