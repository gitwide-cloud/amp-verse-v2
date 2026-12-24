//! Only a paired device can send bytes. Filenames and job IDs are assigned here.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek, Write},
    time::{Duration, Instant},
};
const LIMIT: u64 = 128 * 1024 * 1024;
const CHUNK: usize = 192 * 1024;
const TTL: Duration = Duration::from_secs(900);
const PREFIX: &str = "phone-input:";

// A process exit can bypass NamedTempFile::drop. Never traverse links or delete unrelated files.
pub(super) fn clean_interrupted(root: &std::path::Path) -> Result<()> {
    let dir = root.join("incoming");
    fs::create_dir_all(&dir).map_err(|_| failed())?;
    if !dir.symlink_metadata().is_ok_and(|m| m.file_type().is_dir()) {
        return Err(failed());
    }
    for entry in fs::read_dir(dir).map_err(|_| failed())? {
        let entry = entry.map_err(|_| failed())?;
        if entry.file_type().is_ok_and(|t| t.is_file())
            && entry
                .file_name()
                .to_str()
                .is_some_and(|s| s.starts_with("analysis-") && s.ends_with(".part"))
        {
            fs::remove_file(entry.path()).map_err(|_| failed())?;
        }
    }
    Ok(())
}

pub(super) struct Input {
    file: tempfile::NamedTempFile,
    received: u64,
    hash: Sha256,
    device: String,
    touched: Instant,
    queued: bool,
}
pub(super) fn uploaded(id: &str) -> bool {
    id.starts_with(PREFIX)
}
fn check_size(size: u64) -> Result<()> {
    if !(1..=LIMIT).contains(&size) {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "Phone analysis requires a non-empty song up to 128 MiB.",
        ));
    }
    Ok(())
}
impl Genius {
    pub(super) fn input(
        &mut self,
        ctx: &Ctx,
        device: &str,
        method: &str,
        p: &Value,
    ) -> Result<Value> {
        let a = &p["audio"];
        let hash = a["sha256"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(bad)?;
        let size = a["size"].as_u64().ok_or_else(bad)?;
        check_size(size)?;
        let id = format!(
            "{PREFIX}{:x}",
            Sha256::digest(format!("{device}:{hash}:{size}"))
        );
        if method == "result" {
            if self.jobs.iter().any(|j| j.id == id) {
                return Ok(json!({"pending":true}));
            }
            if self.db()?.features(&id)?["complete"] != true {
                return Err(failed());
            }
            return self.db()?.read(&id);
        }
        if method == "upload" && p.get("offset").is_none() {
            self.inputs
                .retain(|_, v| v.queued || v.touched.elapsed() < TTL);
            if !self.inputs.contains_key(&id) {
                if self.inputs.len() >= 4 || self.inputs.values().any(|v| v.device == device) {
                    return Err(ApiError::new(
                        ErrorCode::Busy,
                        "Another phone upload is active.",
                    ));
                }
                let dir = ctx.data_dir().join("incoming");
                fs::create_dir_all(&dir).map_err(|_| failed())?;
                let file = tempfile::Builder::new()
                    .prefix("analysis-")
                    .suffix(".part")
                    .tempfile_in(dir)
                    .map_err(|_| failed())?;
                self.inputs.insert(
                    id.clone(),
                    Input {
                        file,
                        received: 0,
                        hash: Sha256::new(),
                        device: device.into(),
                        touched: Instant::now(),
                        queued: false,
                    },
                );
                let ctx = ctx.clone();
                let key = id.clone();
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(TTL).await;
                        if !matches!(
                            ctx.ask("genius", "expire_input", json!({"id":key})).await,
                            Outcome::Ok(Value::Bool(true))
                        ) {
                            break;
                        }
                    }
                });
            }
            return Ok(json!({"offset":self.inputs[&id].received}));
        }
        let input = self.inputs.get_mut(&id).ok_or_else(bad)?;
        input.touched = Instant::now();
        match method {
            "upload" if !input.queued => {
                let data = p["data"]
                    .as_str()
                    .filter(|s| s.len() <= CHUNK * 4 / 3)
                    .ok_or_else(bad)?;
                let bytes = STANDARD.decode(data).map_err(|_| bad())?;
                if bytes.is_empty()
                    || p["offset"].as_u64() != Some(input.received)
                    || bytes.len() as u64 > size - input.received
                {
                    return Err(bad());
                }
                if input.file.write_all(&bytes).is_err() {
                    self.inputs.remove(&id);
                    return Err(failed());
                }
                input.received += bytes.len() as u64;
                input.hash.update(bytes);
                Ok(json!({"offset":input.received}))
            }
            "analyze" | "need" if input.received == size => {
                if format!("{:x}", input.hash.clone().finalize()) != hash {
                    self.inputs.remove(&id);
                    return Err(bad());
                }
                let priority = if method == "need" {
                    Priority::Deck
                } else {
                    parse(p["priority"].clone())?
                };
                input.queued = true;
                self.enqueue(vec![id], priority)
            }
            _ => Err(bad()),
        }
    }
    pub(super) fn expire(&mut self, id: &str) -> bool {
        if self
            .inputs
            .get(id)
            .is_some_and(|v| !v.queued && v.touched.elapsed() >= TTL)
        {
            self.inputs.remove(id);
        }
        self.inputs.contains_key(id)
    }
    pub(super) fn input_path(&self, id: &str) -> Option<PathBuf> {
        self.inputs.get(id).map(|v| v.file.path().to_owned())
    }
}

async fn upload(ctx: &Ctx, path: PathBuf) -> Result<Value> {
    let (mut file, a) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut f = fs::File::open(path).map_err(|_| failed())?;
        let meta = f.metadata().map_err(|_| failed())?;
        if !meta.is_file() {
            return Err(bad());
        }
        let size = meta.len();
        check_size(size)?;
        let mut hash = Sha256::new();
        std::io::copy(&mut (&mut f).take(size), &mut hash).map_err(|_| failed())?;
        Ok((
            f,
            json!({"size":size,"sha256":format!("{:x}",hash.finalize())}),
        ))
    })
    .await
    .map_err(|_| failed())??;
    let mut buf = vec![0; CHUNK];
    let size = a["size"].as_u64().ok_or_else(bad)?;
    for retry in 0..4 {
        if retry > 0 {
            tokio::time::sleep(Duration::from_secs(1 << retry)).await;
        }
        let sent = async {
            let resume = forward(ctx, "upload", json!({"audio":a})).await?;
            let mut offset = resume["offset"]
                .as_u64()
                .filter(|v| *v <= size)
                .ok_or_else(bad)?;
            file.seek(std::io::SeekFrom::Start(offset))
                .map_err(|_| failed())?;
            while offset < size {
                let n = buf.len().min((size - offset) as usize);
                file.read_exact(&mut buf[..n]).map_err(|_| failed())?;
                let ack = forward(
                    ctx,
                    "upload",
                    json!({"audio":a,"offset":offset,"data":STANDARD.encode(&buf[..n])}),
                )
                .await?;
                offset += n as u64;
                if ack["offset"] != offset {
                    return Err(bad());
                }
            }
            Ok(())
        }
        .await;
        match sent {
            Ok(()) => return Ok(a),
            Err(e)
                if retry < 3
                    && matches!(
                        e.code,
                        ErrorCode::Failed | ErrorCode::Timeout | ErrorCode::Busy
                    ) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Err(failed())
}
pub(super) async fn phone(ctx: &Ctx, job: &wire::Job, done: usize, total: usize) -> Result<Value> {
    let id = &job.id;
    let catalog = catalog_id(id)?;
    let song = if let Some((_, song_id)) = catalog {
        json!({"title":song_id})
    } else {
        ask(ctx, "library", "song", json!({"id":id})).await?
    };
    let progress = |state: &str| {
        ctx.announce(
            "genius.progress",
            json!({"id":id,"current_title":song["title"],"done":done,"total":total,"state":state}),
        )
    };
    let mut p = json!({"ids":[id],"priority":job.priority});
    if catalog.is_none() && job.stage == "uploading" {
        progress("uploading");
        p["audio"] = upload(ctx, PathBuf::from(song["path"].as_str().ok_or_else(bad)?)).await?;
    }
    progress("running");
    forward(ctx, "analyze", p.clone()).await?;
    // Running is transient. Publish progress without modifying the preparation
    // file twice or leaving it marked running after a phone restart.
    for _ in 0..600 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let v = forward(
            ctx,
            "result",
            json!({"id":id,"audio":p["audio"],"wait":true}),
        )
        .await?;
        if v["pending"] != true {
            return Ok(v);
        }
    }
    Err(ApiError::new(
        ErrorCode::Timeout,
        "Server analysis timed out.",
    ))
}
