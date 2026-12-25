//! Android frees only app-created offline files. No file path comes from the UI.
//! The paired API has no book digest. Compare fresh original bytes on each pass.
use super::*;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct Cleanup {
    current: Option<Arc<Mutex<Job>>>,
}
struct Job {
    key: String,
    job: String,
    state: &'static str,
    approved: Option<String>,
    size: u64,
    checked: u64,
}
impl Job {
    fn status(&self) -> V {
        json!({"job":self.job,"id":self.key,"state":self.state,"size":self.size,"checked":self.checked})
    }
}
impl Client {
    pub(crate) fn cleanup(&mut self, c: &Ctx, method: &str, p: &V) -> R<V> {
        while self.tasks.try_join_next().is_some() {}
        if method == "cleanup_status" {
            let job = self
                .cleanup
                .current
                .as_ref()
                .ok_or_else(missing)?
                .lock()
                .map_err(|_| fail(()))?;
            if p["job"] != job.job {
                return Err(missing());
            }
            return Ok(job.status());
        }
        let key = id(p)?.to_owned();
        let next = if method == "cleanup_preview" {
            if let Some(job) = &self.cleanup.current
                && matches!(
                    job.lock().map_err(|_| fail(()))?.state,
                    "checking" | "removing"
                )
            {
                return Err(ApiError::new(ErrorCode::Busy, "A book is being checked."));
            }
            let db = open(c)?;
            let (_, size) = owner(&db, &key)?;
            if has_transcript(&db, &key)? {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Keep this book offline to protect its local transcript.",
                ));
            }
            let token: String = db
                .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))
                .map_err(fail)?;
            Arc::new(Mutex::new(Job {
                key: key.clone(),
                job: token,
                state: "checking",
                approved: None,
                size,
                checked: 0,
            }))
        } else {
            let next = self.cleanup.current.clone().ok_or_else(missing)?;
            {
                let mut job = next.lock().map_err(|_| fail(()))?;
                if method != "cleanup_remove"
                    || p["confirm"] != true
                    || job.key != key
                    || p["job"] != job.job
                    || job.state != "ready"
                    || job.approved.is_none()
                {
                    return Err(bad());
                }
                job.checked = 0;
                job.state = "removing";
            }
            next
        };
        let reply = next.lock().map_err(|_| fail(()))?.status();
        self.cleanup.current = Some(next.clone());
        let c = c.clone();
        let gate = self.queue.clone();
        self.tasks.spawn(async move {
            let _permit = gate.lock().await;
            let result = verify(&c, &key, &next).await;
            if let Ok(mut job) = next.lock() {
                match result {
                    Ok(Some(digest)) => {
                        job.approved = Some(digest);
                        job.state = "ready";
                    }
                    Ok(None) => {
                        job.approved = None;
                        job.state = "removed";
                    }
                    Err(_) => {
                        job.approved = None;
                        job.state = "failed";
                    }
                }
            }
        });
        Ok(reply)
    }
}
fn has_transcript(db: &Connection, key: &str) -> R<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM transcript WHERE book=?)",
        [key],
        |row| row.get(0),
    )
    .map_err(fail)
}
fn owner(db: &Connection, key: &str) -> R<(String, u64)> {
    let row:(String,i64,i64)=db.query_row("SELECT peer,json_extract(state,'$.got'),count(*) FROM shelf_peers WHERE id=? AND json_extract(state,'$.offline')='done'",[key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(fail)?;
    if row.2 != 1
        || row.1 <= 0
        || row.0.len() != 64
        || !row.0.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(bad());
    }
    Ok((row.0, u64::try_from(row.1).map_err(fail)?))
}
fn managed(c: &Ctx, key: &str, path: &Path, size: u64) -> R<()> {
    let data = c.data_dir();
    let root = data.join("bookshelf").join(key);
    if path.parent() != Some(root.as_path())
        || root.canonicalize().map_err(fail)?
            != data
                .canonicalize()
                .map_err(fail)?
                .join("bookshelf")
                .join(key)
    {
        return Err(bad());
    }
    let stat = path.symlink_metadata().map_err(fail)?;
    if !stat.is_file() || stat.len() != size {
        return Err(bad());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if stat.nlink() != 1 {
            return Err(bad());
        }
    }
    Ok(())
}
async fn verify(c: &Ctx, key: &str, job: &Arc<Mutex<Job>>) -> R<Option<String>> {
    let db = open(c)?;
    let (server, total) = owner(&db, key)?;
    let (_, local) = record(&db, key)?;
    let detail = json!({"op":"detail","source":server,"id":key});
    let data = remote(c, detail.clone()).await?;
    let list = data["tracks"].as_array().ok_or_else(bad)?;
    if id(&data["book"])? != key || list.len() != local.len() || list.is_empty() {
        return Err(bad());
    }
    let mut digest = Sha256::new();
    digest.update(server.as_bytes());
    let mut files = vec![];
    let mut got = 0u64;
    for (i, (track, entry)) in list.iter().zip(&local).enumerate() {
        let len = track["length"]
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(bad)?;
        let ext = track["ext"]
            .as_str()
            .filter(|s| s.len() <= 4 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            .ok_or_else(bad)?;
        let rev = format!("{:x}", Sha256::digest(format!("{server}:{track}")));
        let path = c
            .data_dir()
            .join("bookshelf")
            .join(key)
            .join(format!("{i}-{rev}.{ext}"));
        if Path::new(entry["path"].as_str().ok_or_else(bad)?) != path {
            return Err(bad());
        }
        managed(c, key, &path, len)?;
        digest.update(rev.as_bytes());
        let mut file = fs::File::open(&path).map_err(fail)?;
        let mut offset = 0;
        let mut buf = vec![0u8; CHUNK as usize];
        let mut sum = Sha256::new();
        while offset < len {
            let mobile = c.settings().get()["download_on_mobile_data"] == true;
            let v=remote(c,json!({"op":"read","id":key,"source":server,"expected":track,"offset":offset,"track":i,"mobile":mobile})).await?;
            let n = (len - offset).min(CHUNK) as usize;
            file.read_exact(&mut buf[..n]).map_err(fail)?;
            if v["length"] != len
                || v["offset"] != offset
                || STANDARD
                    .decode(v["data"].as_str().ok_or_else(bad)?)
                    .map_err(fail)?
                    != buf[..n]
            {
                return Err(bad());
            }
            sum.update(&buf[..n]);
            offset += n as u64;
            got = got
                .checked_add(n as u64)
                .filter(|n| *n <= total)
                .ok_or_else(bad)?;
            job.lock().map_err(|_| fail(()))?.checked = got;
        }
        let hash: [u8; 32] = sum.finalize().into();
        digest.update(hash);
        files.push((path, len, hash));
    }
    if got != total || remote(c, detail).await?["tracks"] != data["tracks"] {
        return Err(bad());
    }
    let signature = format!("{:x}", digest.finalize());
    let approved = job.lock().map_err(|_| fail(()))?.approved.clone();
    if approved.is_none() {
        return Ok(Some(signature));
    }
    if approved != Some(signature) {
        return Err(bad());
    }
    let mut staged = Vec::new();
    // Rename into private, newly reserved sibling files before the database
    // transaction. Restore on failure. Only the isolated, verified files may go.
    let result = (|| -> R<()> {
        for (path, len, hash) in files {
            managed(c, key, &path, len)?;
            let mut f = fs::File::open(&path).map_err(fail)?;
            let mut sha = Sha256::new();
            std::io::copy(&mut f, &mut sha).map_err(fail)?;
            if hash != <[u8; 32]>::from(sha.finalize()) {
                return Err(bad());
            }
            drop(f);
            let store = tempfile::Builder::new()
                .prefix(".retire-")
                .tempdir_in(path.parent().ok_or_else(bad)?)
                .map_err(fail)?
                .keep();
            let dest = store.join("copy");
            fs::rename(&path, &dest).map_err(fail)?;
            staged.push((path, dest));
        }
        let tx = db.unchecked_transaction().map_err(fail)?;
        if owner(&tx, key)? != (server.clone(), total) {
            return Err(bad());
        }
        let (data, tracks) = record(&tx, key)?;
        if tracks != local || has_transcript(&tx, key)? {
            return Err(bad());
        }
        let mut state = read_state(&tx, &server, key)?;
        state["history"] = data;
        state["offline"] = json!("none");
        state["got"] = json!(0);
        save(&tx, &server, key, &state)?;
        tx.execute("DELETE FROM books WHERE id=?", [key])
            .map_err(fail)?;
        tx.commit().map_err(fail)
    })();
    for (path, dest) in staged {
        if result.is_ok() {
            fs::remove_file(&dest).map_err(fail)?;
        } else if !path.try_exists().unwrap_or(true) {
            fs::rename(&dest, path).map_err(fail)?;
        }
        if let Some(parent) = dest.parent() {
            let _ = fs::remove_dir(parent);
        }
    }
    result?;
    c.announce(
        "bookshelf.download",
        json!({"id":key,"state":"none","got":0,"size":total}),
    );
    c.announce("bookshelf.changed", json!({"id":key}));
    Ok(None)
}
