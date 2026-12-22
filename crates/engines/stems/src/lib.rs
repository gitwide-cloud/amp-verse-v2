mod cache;
mod separate;
pub mod wire;
use amp_engine_sdk::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use wire::*;
type Result<T> = std::result::Result<T, ApiError>;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the stem options.")
}
fn failed() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "Could not process stems. Check the local model, runtime and cache.",
    )
}
fn busy() -> ApiError {
    ApiError::new(
        ErrorCode::Busy,
        "Cancel preparation or wait for it to finish.",
    )
}
async fn ask(ctx: &Ctx, engine: &str, method: &str, p: Value) -> Result<Value> {
    match ctx.ask(engine, method, p).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
async fn source(ctx: &Ctx, id: &str) -> Result<PathBuf> {
    let song = ask(ctx, "library", "song", json!({"id":id})).await?;
    Ok(song["path"].as_str().ok_or_else(failed)?.into())
}
fn pcm(path: &Path) -> Result<(Vec<f32>, String)> {
    let pcm = amp_pcm::decode(path).map_err(|_| failed())?;
    let mut digest = Sha256::new();
    for frame in pcm.chunks(4096) {
        let mut bytes = [0u8; 16384];
        for (buf, sample) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(frame) {
            buf.copy_from_slice(&sample.to_le_bytes())
        }
        digest.update(&bytes[..frame.len() * 4])
    }
    Ok((pcm, format!("{:x}", digest.finalize())))
}
struct Batch {
    cancel: AtomicBool,
    status: Mutex<Progress>,
    dir: PathBuf,
    quality: String,
    cap: u64,
    lite: bool,
}
impl Batch {
    fn prepare(&self, path: &Path, id: &str) -> Result<()> {
        let (audio, hash) = pcm(path)?;
        if self.cancel.load(Ordering::Acquire) {
            return Err(busy());
        }
        let vocals = separate::separate(&audio, &self.cancel).map_err(|_| failed())?;
        if self.cancel.load(Ordering::Acquire) {
            return Err(busy());
        }
        cache::store(
            &self.dir,
            id,
            &hash,
            &audio,
            &vocals,
            &self.quality,
            self.cap,
        )
        .map_err(|_| failed())
    }
    async fn run(self: Arc<Self>, ctx: Ctx, ids: Vec<String>) {
        for id in ids {
            if self.cancel.load(Ordering::Acquire) {
                break;
            }
            if self.lite {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            if self.cancel.load(Ordering::Acquire) {
                break;
            }
            {
                let mut progress = self.status.lock().unwrap();
                progress.song = Some(id.clone());
                ctx.announce("stems.progress", &*progress);
            }
            let batch = self.clone();
            let ok = match source(&ctx, &id).await {
                Ok(path) => tokio::task::spawn_blocking(move || batch.prepare(&path, &id))
                    .await
                    .is_ok_and(|v| v.is_ok()),
                Err(_) => false,
            };
            let mut p = self.status.lock().unwrap();
            if ok {
                p.completed += 1
            } else if !self.cancel.load(Ordering::Acquire) {
                p.failed += 1
            }
            p.song = None;
            ctx.announce("stems.progress", &*p)
        }
        let mut p = self.status.lock().unwrap();
        p.running = false;
        p.cancelled = self.cancel.load(Ordering::Acquire);
        ctx.announce("stems.progress", &*p)
    }
}
#[derive(Default)]
pub struct Stems {
    lite: bool,
    batch: Option<Arc<Batch>>,
    task: Option<tokio::task::JoinHandle<()>>,
    render: Option<tempfile::TempPath>,
}

impl Stems {
    pub fn new(lite: bool) -> Self {
        Self {
            lite,
            ..Self::default()
        }
    }
    fn cancel(&self) {
        if let Some(b) = &self.batch {
            b.cancel.store(true, Ordering::Release)
        }
    }
    fn progress(&self) -> Progress {
        self.batch
            .as_ref()
            .map(|b| b.status.lock().unwrap().clone())
            .unwrap_or_default()
    }
    async fn run(&mut self, r: Request, ctx: &Ctx) -> Result<Value> {
        let mut settings = ctx.settings().get();
        let dir = ctx.data_dir().join("cache");
        let cap = settings["cap"].as_u64().unwrap_or(10_000_000_000);
        let quality = settings["quality"].as_str().unwrap_or("compact").to_owned();
        let p = r.params;
        let m = r.method.as_str();
        match m {
            "status" => Ok(json!(self.progress())),
            "cancel" => {
                self.cancel();
                Ok(Value::Null)
            }
            "cache" => Ok(json!(Cache {
                size: cache::size(&dir).map_err(|_| failed())?,
                cap,
                quality
            })),
            "render" => {
                if !matches!(r.origin,Origin::Engine{engine} if matches!(engine.as_str(),"player"|"dj"))
                {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only playback engines may render.",
                    ));
                }
                let id = p["id"].as_str().ok_or_else(bad)?.to_owned();
                let part = match p["part"].as_str() {
                    Some("vocals") => true,
                    Some("instrumental") => false,
                    _ => return Err(bad()),
                };
                let path = source(ctx, &id).await?;
                let out = ctx.data_dir().join("render");
                let file =
                    tokio::task::spawn_blocking(move || render(&path, &dir, &out, &id, part))
                        .await
                        .map_err(|_| failed())??;
                let reply = json!({"path":file.to_path_buf()});
                self.render = Some(file);
                Ok(reply)
            }
            _ if self.progress().running => Err(busy()),
            "set_cache_cap" => {
                let gb = p["gb"]
                    .as_f64()
                    .filter(|g| (0.001..=10000.).contains(g))
                    .ok_or_else(bad)?;
                let bytes = (gb * 1e9) as u64;
                settings["cap"] = json!(bytes);
                ctx.settings().set(settings)?;
                cache::enforce(&dir, bytes).map_err(|_| failed())?;
                Ok(Value::Null)
            }
            "clear_cache" => {
                self.render = None;
                cache::enforce(&dir, 0).map_err(|_| failed())?;
                Ok(Value::Null)
            }
            "set_quality" => {
                if !matches!(p["quality"].as_str(), Some("compact" | "standard" | "high")) {
                    return Err(bad());
                }
                settings["quality"] = p["quality"].clone();
                ctx.settings().set(settings)?;
                Ok(Value::Null)
            }
            "prepare" | "prepare_playlist" => {
                let v = if m == "prepare_playlist" {
                    let id = p["playlist_id"].as_str().ok_or_else(bad)?;
                    ask(ctx, "playlists", "get", json!({"id":id})).await?
                } else {
                    p
                };
                let mut ids: Vec<String> =
                    serde_json::from_value(v["song_ids"].clone()).map_err(|_| bad())?;
                let mut unique = HashSet::new();
                ids.retain(|s| unique.insert(s.clone()));
                if ids.is_empty()
                    || ids.len() > 1000
                    || ids.iter().any(|s| s.trim().is_empty() || s.len() > 512)
                {
                    return Err(bad());
                }
                let progress = Progress {
                    running: true,
                    total: ids.len(),
                    ..Default::default()
                };
                let batch = Arc::new(Batch {
                    cancel: AtomicBool::new(false),
                    status: Mutex::new(progress.clone()),
                    dir,
                    cap,
                    quality,
                    lite: self.lite,
                });
                self.batch = Some(batch.clone());
                self.task = Some(tokio::spawn(batch.run(ctx.clone(), ids)));
                Ok(json!(progress))
            }
            _ => Err(ApiError::new(
                ErrorCode::NotImplemented,
                "Unknown stem method.",
            )),
        }
    }
}
fn render(
    path: &Path,
    dir: &Path,
    out: &Path,
    id: &str,
    voice: bool,
) -> Result<tempfile::TempPath> {
    let (audio, hash) = pcm(path)?;
    let (vocals, music) = cache::load(dir, id, &hash, &audio)
        .map_err(|_| ApiError::new(ErrorCode::NotFound, "Prepare this song first."))?;
    let mut f = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile_in(out)
        .map_err(|_| failed())?;
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w =
        hound::WavWriter::new(std::io::BufWriter::new(&mut f), spec).map_err(|_| failed())?;
    for x in if voice { vocals } else { music } {
        w.write_sample(x).map_err(|_| failed())?
    }
    w.finalize().map_err(|_| failed())?;
    Ok(f.into_temp_path())
}
#[async_trait::async_trait]
impl Engine for Stems {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "stems".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            topics: vec!["stems.progress".into()],
            module: None,
            topic_permissions: Default::default(),
            depends_on: ["library", "playlists"].map(|s| s.parse().unwrap()).into(),
            methods: [
                "prepare",
                "prepare_playlist",
                "cancel",
                "status",
                "cache",
                "set_cache_cap",
                "clear_cache",
                "set_quality",
                "render",
            ]
            .map(|m| {
                let mut spec = MethodSpec::local(m);
                if m == "render" {
                    spec.allowed = vec![OriginKind::Engine];
                    spec.timeout_ms = 120000
                }
                spec
            })
            .into(),
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<()> {
        for sub in ["cache", "render"] {
            std::fs::create_dir_all(ctx.data_dir().join(sub)).map_err(|_| failed())?
        }
        Ok(())
    }
    async fn handle(&mut self, r: Request, ctx: &Ctx) -> Outcome {
        match self.run(r, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.cancel();
        if let Some(t) = self.task.take() {
            let _ = t.await;
        }
        self.render = None
    }
}
#[cfg(test)]
mod tests;
