//! Paired device backup. Signed inventories and independently verified blocks.
//! A device never supplies a server path or an owner. Only verified audio reaches Library.
use super::*;

fn staging(ctx: &Ctx, device: &str) -> Result<PathBuf> {
    if !digest(device) {
        return Err(denied());
    }
    let dir = ctx.data_dir().join("backup-staging");
    fs::create_dir_all(&dir).map_err(|_| failed())?;
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(denied());
    }
    Ok(dir.join(format!("{device}.part")))
}
fn remember(ctx: &Ctx, device: &str, local: &str, song: &str) -> Result<()> {
    let db = db(ctx)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS backup_links(device TEXT,local_id TEXT,song TEXT,PRIMARY KEY(device,local_id));").map_err(|_|failed())?;
    db.execute("INSERT INTO backup_links VALUES(?1,?2,?3) ON CONFLICT(device,local_id) DO UPDATE SET song=excluded.song",params![device,local,song]).map_err(|_|failed())?;
    Ok(())
}

fn backup_hashes(path: &Path, stamp: &Value) -> Result<(String, Vec<String>)> {
    let meta = path.symlink_metadata().map_err(|_| failed())?;
    let modified = meta.modified().map_err(|_| failed())?;
    if !meta.is_file()
        || stamp != &json!([meta.len(), modified])
        || path.canonicalize().map_err(|_| failed())? != path
    {
        return Err(bad());
    }
    hashes(path)
}

fn hashes(path: &Path) -> Result<(String, Vec<String>)> {
    use std::io::Read;
    let meta = path.symlink_metadata().map_err(|_| failed())?;
    if !meta.is_file() || !(1..=MAX).contains(&meta.len()) {
        return Err(bad());
    }
    let mut file = fs::File::open(path).map_err(|_| failed())?;
    let mut left = meta.len();
    let mut whole = Sha256::new();
    let mut blocks = Vec::new();
    let mut buffer = vec![0; CHUNK];
    while left > 0 {
        let n = left.min(CHUNK as u64) as usize;
        file.read_exact(&mut buffer[..n]).map_err(|_| failed())?;
        whole.update(&buffer[..n]);
        blocks.push(format!("{:x}", Sha256::digest(&buffer[..n])));
        left -= n as u64;
    }
    Ok((format!("{:x}", whole.finalize()), blocks))
}

fn missing_blocks(path: &Path, total: u64, blocks: &[String]) -> Result<Vec<usize>> {
    use std::io::Read;
    if !(1..=MAX).contains(&total)
        || blocks.len() != total.div_ceil(CHUNK as u64) as usize
        || blocks.iter().any(|v| !digest(v))
    {
        return Err(bad());
    }
    if let Ok(meta) = path.symlink_metadata()
        && !meta.is_file()
    {
        return Err(denied());
    }
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|_| failed())?;
    let prior = file.metadata().map_err(|_| failed())?.len();
    file.set_len(total).map_err(|_| failed())?;
    let mut missing = Vec::new();
    let mut buf = vec![0; CHUNK];
    for (i, expected) in blocks.iter().enumerate() {
        let start = (i * CHUNK) as u64;
        let end = (start + CHUNK as u64).min(total);
        let n = (end - start) as usize;
        if end > prior {
            missing.push(i);
            continue;
        }
        file.read_exact(&mut buf[..n]).map_err(|_| failed())?;
        if format!("{:x}", Sha256::digest(&buf[..n])) != *expected {
            missing.push(i)
        }
    }
    Ok(missing)
}
pub(crate) async fn receive(ctx: &Ctx, device: &str, name: &str, p: Value) -> Result<Value> {
    use std::io::{Seek, Write};
    let path = staging(ctx, device)?;
    let hash = p["hash"].as_str().filter(|s| digest(s)).ok_or_else(bad)?;
    let total = p["total"]
        .as_u64()
        .filter(|n| (1..=MAX).contains(n))
        .ok_or_else(bad)?;
    let local = p["id"]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 512 && !v.chars().any(char::is_control))
        .ok_or_else(bad)?;
    match p["op"].as_str() {
        Some("offer") => {
            let known: Option<String> = db(ctx)?
                .query_row(
                    "SELECT song FROM uploads WHERE id=?1 AND size=?2",
                    params![hash, total],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| failed())?;
            if let Some(song) = known {
                let current = ok(ctx.ask("library", "song", json!({"id":song})).await)?;
                let check = stream_song(current, json!({"sha256":true}), 0).await?;
                if check != hash {
                    return Err(failed());
                }
                remember(ctx, device, local, &song)?;
                return Ok(json!({"song_id":song,"id":hash,"exact":true}));
            }
            if p["audio_id"].is_object() {
                let matched = ok(ctx
                    .ask(
                        "library",
                        "backup_match",
                        json!({"audio_id":p["audio_id"],"audio_hash":p["audio_hash"]}),
                    )
                    .await)?;
                if let Some(song) = matched.as_str() {
                    remember(ctx, device, local, song)?;
                    return Ok(json!({"song_id":song,"exact":false}));
                }
            }
            let used: u64 = db(ctx)?
                .query_row("SELECT COALESCE(SUM(size),0) FROM uploads", [], |r| {
                    r.get(0)
                })
                .map_err(|_| failed())?;
            if used.saturating_add(total) > CAP {
                return Err(busy());
            }
            let blocks: Vec<String> = parse(p["blocks"].clone())?;
            let missing =
                tokio::task::spawn_blocking(move || missing_blocks(&path, total, &blocks))
                    .await
                    .map_err(|_| failed())??;
            Ok(json!({"missing":missing}))
        }
        Some("block") => {
            let offset = p["offset"]
                .as_u64()
                .filter(|n| *n < total && n % CHUNK as u64 == 0)
                .ok_or_else(bad)?;
            let data = STANDARD
                .decode(p["data"].as_str().ok_or_else(bad)?)
                .map_err(|_| bad())?;
            if data.len() as u64 != (total - offset).min(CHUNK as u64)
                || p["block"] != format!("{:x}", Sha256::digest(&data))
            {
                return Err(bad());
            }
            if !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() == total)
            {
                return Err(denied());
            }
            let mut file = fs::OpenOptions::new()
                .write(true)
                .open(path)
                .map_err(|_| failed())?;
            file.seek(io::SeekFrom::Start(offset))
                .and_then(|_| file.write_all(&data))
                .map_err(|_| failed())?;
            Ok(json!({"offset":offset}))
        }
        Some("finish") => {
            let ext = p["ext"]
                .as_str()
                .filter(|s| valid_ext(s))
                .ok_or_else(bad)?
                .to_owned();
            let title: String = p["title"]
                .as_str()
                .ok_or_else(bad)?
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect();
            let used: u64 = db(ctx)?
                .query_row("SELECT COALESCE(SUM(size),0) FROM uploads", [], |r| {
                    r.get(0)
                })
                .map_err(|_| failed())?;
            if used.saturating_add(total) > CAP {
                return Err(busy());
            }
            let saved = path.clone();
            let expected = hash.to_owned();
            let file = tokio::task::spawn_blocking(move || {
                if !saved
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() == total)
                {
                    return Err(bad());
                }
                let mut file =
                    NamedTempFile::new_in(saved.parent().ok_or_else(bad)?).map_err(|_| failed())?;
                io::copy(&mut fs::File::open(saved).map_err(|_| failed())?, &mut file)
                    .map_err(|_| failed())?;
                if hashes(file.path())?.0 != expected {
                    return Err(bad());
                }
                Ok(file)
            })
            .await
            .map_err(|_| failed())??;
            let receipt = commit(
                ctx,
                device,
                name,
                Pending {
                    file,
                    transfer: String::new(),
                    last: Instant::now(),
                    title,
                    ext,
                    total,
                    written: total,
                    hash: Sha256::new(),
                },
                hash.into(),
            )
            .await?;
            remember(
                ctx,
                device,
                local,
                receipt["song_id"].as_str().ok_or_else(failed)?,
            )?;
            let _ = fs::remove_file(path);
            Ok(receipt)
        }
        _ => Err(bad()),
    }
}

impl Server {
    pub(crate) async fn backup_audio(&self, ctx: &Ctx, p: &Value) -> Result<Value> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let song = &p["song"];
        let path = PathBuf::from(song["path"].as_str().ok_or_else(bad)?);
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .ok_or_else(bad)?
            .to_ascii_lowercase();
        if !valid_ext(&ext) {
            return Err(bad());
        }
        let file_path = path.clone();
        let stamp = p["stamp"].clone();
        let (hash, blocks) = tokio::task::spawn_blocking(move || backup_hashes(&file_path, &stamp))
            .await
            .map_err(|_| failed())??;
        let mut file = tokio::fs::File::open(path).await.map_err(|_| failed())?;
        let total = file.metadata().await.map_err(|_| failed())?.len();
        if song["size"] != total {
            return Err(bad());
        }
        let id = &p["id"];
        let offer=self.send(ctx,"backup_audio",json!({"op":"offer","id":id,"total":total,"hash":hash,"blocks":blocks,"audio_id":song["audio_id"],"audio_hash":song["audio_hash"]})).await?;
        if offer["song_id"].is_string() {
            return Ok(offer);
        }
        let missing: Vec<usize> = parse(offer["missing"].clone())?;
        if missing.len() > blocks.len() || !missing.windows(2).all(|w| w[0] < w[1]) {
            return Err(bad());
        }
        let mut buf = vec![0; CHUNK];
        for i in missing {
            let block = blocks.get(i).ok_or_else(bad)?;
            let offset = (i * CHUNK) as u64;
            let n = (total - offset).min(CHUNK as u64) as usize;
            file.seek(std::io::SeekFrom::Start(offset))
                .await
                .map_err(|_| failed())?;
            file.read_exact(&mut buf[..n]).await.map_err(|_| failed())?;
            let reply=self.send(ctx,"backup_audio",json!({"op":"block","id":id,"hash":hash,"total":total,"offset":offset,"block":block,"data":STANDARD.encode(&buf[..n])})).await?;
            if reply["offset"] != offset {
                return Err(bad());
            }
            ctx.announce(
                "server.upload_progress",
                json!({"id":id,"bytes":offset+n as u64,"total":total}),
            );
        }
        self.send(ctx,"backup_audio",json!({"op":"finish","id":id,"hash":hash,"total":total,"title":song["title"],"ext":ext})).await
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queued_backup_rechecks_file_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().canonicalize().unwrap().join("fixture");
        fs::write(&path, b"audio").unwrap();
        let meta = path.metadata().unwrap();
        let stamp = json!([meta.len(), meta.modified().ok()]);
        assert!(backup_hashes(&path, &stamp).is_ok());
        fs::write(&path, b"changed").unwrap();
        assert!(backup_hashes(&path, &stamp).is_err());
    }
    #[test]
    fn sparse_resume_only_requests_damaged_blocks() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("fixture");
        let mut audio = vec![7; 2 * CHUNK + 13];
        fs::write(&path, &audio).unwrap();
        let (whole, blocks) = hashes(&path).unwrap();
        audio[CHUNK + 4] = 8;
        fs::write(&path, &audio).unwrap();
        assert_ne!(hashes(&path).unwrap().0, whole);
        assert_eq!(
            missing_blocks(&path, audio.len() as u64, &blocks).unwrap(),
            vec![1]
        );
        assert!(missing_blocks(&path, MAX + 1, &blocks).is_err());
    }
}
