//! A playback request pins one byte representation for the entire stream.
//! Downloads, integrity checks and partner copies never enter this module.
use super::*;
use std::time::Duration;

#[cfg(all(test, not(target_os = "android")))]
#[path = "stream_variant_tests.rs"]
mod tests;

fn unavailable() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "This playback copy is unavailable. Restart playback.",
    )
}

pub(super) async fn select(ctx: &Ctx, mut song: Value) -> Result<Value> {
    if song["require_opus"] == true
        && !song["variant"].is_null()
        && !song["variant"]
            .as_str()
            .is_some_and(|v| v.starts_with("opus-"))
    {
        return Err(bad());
    }
    let requested = match &song["variant"] {
        Value::Null => None,
        Value::String(s) if s == "original" => return Ok(song),
        Value::String(s)
            if s.strip_prefix("mp3-")
                .or_else(|| s.strip_prefix("opus-"))
                .is_some_and(|hash| {
                    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                }) =>
        {
            Some(s.clone())
        }
        _ => return Err(bad()),
    };
    let strict = requested.is_none() && song["require_opus"] == true;
    if !strict && requested.is_none() && song["low_bandwidth"] != true {
        song["variant"] = json!("original");
        return Ok(song);
    }
    #[cfg(not(target_os = "android"))]
    {
        let opus = requested
            .as_deref()
            .map_or(strict || song["accept_opus"] == true, |key| {
                key.starts_with("opus-")
            });
        let root = ctx.data_dir().join("stream-variants");
        let path = PathBuf::from(song["path"].as_str().ok_or_else(failed)?);
        // An encode runs independently after work() starts. Never make a
        // new stream wait for a whole track. Only pinned reads need that exact copy.
        let warming = requested.is_none() && song["prefetch"] == true;
        let wait = if requested.is_some() {
            8000
        } else if warming {
            300
        } else {
            // Allow a cold compact encode to finish before pinning the original on slow links.
            5000
        };
        let result = tokio::time::timeout(
            Duration::from_millis(wait),
            compact::get(root, path, requested.as_deref(), opus, strict),
        )
        .await;
        if (warming || strict) && result.is_err() {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Preparing compressed audio.",
            ));
        }
        if let Ok(Some((key, path, size))) = result {
            song["variant"] = json!(key);
            song["path"] = json!(path);
            song["size"] = json!(size);
            return Ok(song);
        }
    }
    #[cfg(target_os = "android")]
    let _ = ctx;
    // A client already seeking inside a compact copy must never receive
    // bytes from another representation, even after eviction or source edits.
    if strict || requested.is_some() {
        return Err(unavailable());
    }
    song["variant"] = json!("original");
    Ok(song)
}

#[cfg(not(target_os = "android"))]
mod compact {
    use super::*;
    use rusty_mp3::{Mp3Encoder, Mp3EncoderConfig};
    use sha2::{Digest, Sha256};
    use std::{
        collections::HashMap,
        fs,
        io::Seek,
        sync::{LazyLock, Mutex},
        time::Instant,
    };
    use tokio::sync::watch;

    const MAX_WORKERS: usize = 2;
    const MAX_ENTRIES: usize = 256;
    const MAX_BYTES: u64 = 1_000_000_000;
    const MAX_SECONDS: u64 = 20 * 60;
    const RATE: u32 = 48000;
    const KBPS: u32 = 96;
    const LEASE: Duration = Duration::from_secs(180);
    type ActiveJobs = HashMap<PathBuf, watch::Receiver<bool>>;
    static JOBS: LazyLock<Mutex<ActiveJobs>> = LazyLock::new(Default::default);
    static PUBLISH: Mutex<()> = Mutex::new(());

    #[derive(Clone)]
    struct Source {
        key: String,
        input: PathBuf,
        output: PathBuf,
        len: u64,
        modified: SystemTime,
        opus: bool,
        fast: bool,
    }
    impl Source {
        fn new(
            root: PathBuf,
            input: PathBuf,
            opus: bool,
            strict: bool,
            requested: Option<&str>,
        ) -> Option<Self> {
            let meta = fs::metadata(&input).ok()?;
            let len = meta.len();
            if !meta.is_file() || len == 0 {
                return None;
            }
            let modified = meta.modified().ok()?;
            let mut hash = Sha256::new();
            let codec = if opus { "opus" } else { "mp3" };
            hash.update(format!("amp-{codec}-96-48k-v1"));
            hash.update(len.to_le_bytes());
            hash.update(
                modified
                    .duration_since(UNIX_EPOCH)
                    .ok()?
                    .as_nanos()
                    .to_le_bytes(),
            );
            hash.update(input.as_os_str().as_encoded_bytes());
            let mut key = format!("{codec}-{:x}", hash.clone().finalize());
            let fast = strict || (opus && requested.is_some_and(|v| v != key));
            if fast {
                hash.update(b"fast-2");
                key = format!("{codec}-{:x}", hash.finalize());
            }
            fs::create_dir_all(&root).ok()?;
            if !fs::symlink_metadata(&root).ok()?.is_dir() {
                return None;
            }
            let output = root.join(format!("{key}.{codec}"));
            Some(Self {
                input,
                output,
                len,
                modified,
                opus,
                fast,
                key,
            })
        }

        fn cached(&self) -> Option<u64> {
            let meta = fs::symlink_metadata(&self.output).ok()?;
            if !meta.is_file() || meta.len() == 0 || (!self.fast && meta.len() >= self.len) {
                return None;
            }
            // Refresh a short lease on active tracks so the next seek can
            // reopen the same file. Do not write or touch the source.
            if meta.modified().ok()?.elapsed().ok()? > Duration::from_secs(30) {
                fs::OpenOptions::new()
                    .write(true)
                    .open(&self.output)
                    .ok()?
                    .set_modified(SystemTime::now())
                    .ok()?;
            }
            Some(meta.len())
        }

        fn samples(
            &self,
            mut emit: impl FnMut(&[f32]) -> std::result::Result<(), String>,
        ) -> std::result::Result<(), String> {
            let started = Instant::now();
            let mut frames = 0;
            amp_pcm::blocks(&self.input, 0., |pcm, seconds| {
                if frames == 0
                    && seconds > 0.
                    && (seconds > MAX_SECONDS as f64
                        || !self.fast && seconds * (KBPS * 125) as f64 >= self.len as f64)
                {
                    return Err("Keep original".into());
                }
                frames += (pcm.len() / 2) as u64;
                if frames > MAX_SECONDS * u64::from(RATE)
                    || started.elapsed() > Duration::from_secs(60)
                {
                    return Err("Conversion limit".into());
                }
                emit(&pcm)
            })
        }

        fn mp3(&self, out: &mut fs::File) -> Option<()> {
            let mut encoder = Mp3Encoder::new(Mp3EncoderConfig {
                bitrate_kbps: KBPS,
                vbr_quality: None,
            });
            let mut written = 0;
            let mut drain = |encoder: &mut Mp3Encoder| -> Option<()> {
                while let Ok(packet) = encoder.next_packet() {
                    written += packet.len() as u64;
                    if written >= self.len {
                        return None;
                    }
                    out.write_all(&packet).ok()?;
                }
                Some(())
            };
            self.samples(|pcm| {
                encoder
                    .push_pcm_f32(pcm, 2, RATE)
                    .map_err(|_| "Unsupported audio")?;
                drain(&mut encoder).ok_or_else(|| "Keep original".into())
            })
            .ok()?;
            encoder.finish();
            drain(&mut encoder)?;
            if written == 0 {
                return None;
            }
            out.rewind().ok()?;
            out.write_all(encoder.lame_tag_frame()?).ok()
        }

        fn encode(&self) -> Option<()> {
            let root = self.output.parent()?;
            let mut tmp = tempfile::NamedTempFile::new_in(root).ok()?;
            if self.opus {
                let mut out = std::io::BufWriter::new(tmp.as_file_mut());
                amp_pcm::write_opus(&mut out, KBPS, if self.fast { 2 } else { 10 }, |emit| {
                    self.samples(emit)
                })
                .ok()?;
                out.flush().ok()?;
            } else {
                self.mp3(tmp.as_file_mut())?;
            }
            tmp.flush().ok()?;
            let written = tmp.as_file().metadata().ok()?.len();
            if written == 0 || !self.fast && written >= self.len {
                return None;
            }
            let now = fs::metadata(&self.input).ok()?;
            if now.len() != self.len || now.modified().ok()? != self.modified {
                return None;
            }
            let _guard = PUBLISH.lock().ok()?;
            make_room(root, written)?;
            tmp.persist_noclobber(&self.output).ok()?;
            Some(())
        }
    }

    fn make_room(root: &Path, size: u64) -> Option<()> {
        let mut entries = Vec::new();
        let mut total = size;
        for entry in fs::read_dir(root).ok()? {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let Some(hash) = name.to_str().and_then(|s| {
                s.strip_prefix("mp3-")
                    .and_then(|rest| rest.strip_suffix(".mp3"))
                    .or_else(|| {
                        s.strip_prefix("opus-")
                            .and_then(|rest| rest.strip_suffix(".opus"))
                    })
            }) else {
                continue;
            };
            if hash.len() != 64
                || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                || !entry.file_type().ok()?.is_file()
            {
                continue;
            }
            let meta = entry.metadata().ok()?;
            total = total.checked_add(meta.len())?;
            entries.push((meta.modified().ok()?, meta.len(), entry.path()));
        }
        entries.sort_unstable();
        let mut count = entries.len() + 1;
        for (modified, len, path) in entries {
            if count <= MAX_ENTRIES && total <= MAX_BYTES {
                break;
            }
            if modified.elapsed().ok()? < LEASE {
                return None;
            }
            fs::remove_file(path).ok()?;
            total -= len;
            count -= 1;
        }
        (count <= MAX_ENTRIES && total <= MAX_BYTES).then_some(())
    }

    fn work(source: Source) -> Option<watch::Receiver<bool>> {
        let mut jobs = JOBS.lock().ok()?;
        if let Some(active) = jobs.get(&source.output) {
            return Some(active.clone());
        }
        if jobs.len() >= MAX_WORKERS {
            return None;
        }
        let (tx, rx) = watch::channel(false);
        jobs.insert(source.output.clone(), rx.clone());
        tokio::spawn(async move {
            let key = source.output.clone();
            let ok = tokio::task::spawn_blocking(move || {
                source.cached().map(|_| ()).or_else(|| source.encode())
            })
            .await
            .ok()
            .flatten()
            .is_some();
            if let Ok(mut jobs) = JOBS.lock() {
                jobs.remove(&key);
            }
            tx.send_replace(ok);
        });
        Some(rx)
    }

    #[tokio::test]
    async fn slow_encode_falls_back_after_five_seconds() {
        let _slot = tests::FIXTURE.lock().await;
        let profile = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), profile.path().to_owned());
        let tone = amp_pcm::tone();
        let source = Source::new(
            ctx.data_dir().join("stream-variants"),
            tone.path().to_owned(),
            false,
            false,
            None,
        )
        .unwrap();
        // Hold the encoder open past the deadline, as on a slow network share.
        let (tx, rx) = watch::channel(false);
        JOBS.lock().unwrap().insert(source.output.clone(), rx);
        let started = tokio::time::Instant::now();
        let result = tokio::time::timeout(
            Duration::from_secs(6),
            select(&ctx, json!({"path":tone.path(), "low_bandwidth":true})),
        )
        .await;
        assert!(started.elapsed() >= Duration::from_secs(5));
        let warming = select(
            &ctx,
            json!({"path":tone.path(), "low_bandwidth":true, "prefetch":true}),
        )
        .await;
        JOBS.lock().unwrap().remove(&source.output);
        assert_eq!(warming.unwrap_err().code, ErrorCode::Busy);
        drop(tx);
        assert_eq!(result.unwrap().unwrap()["variant"], "original");
    }

    pub(super) async fn get(
        root: PathBuf,
        input: PathBuf,
        requested: Option<&str>,
        opus: bool,
        strict: bool,
    ) -> Option<(String, PathBuf, u64)> {
        let requested_key = requested.map(str::to_owned);
        let (source, found) = tokio::task::spawn_blocking(move || {
            let source = Source::new(root, input, opus, strict, requested_key.as_deref())?;
            let found = source.cached();
            Some((source, found))
        })
        .await
        .ok()??;
        if requested.is_some_and(|v| v != source.key) {
            return None;
        }
        let size = if let Some(size) = found {
            size
        } else {
            let mut rx = loop {
                if let Some(rx) = work(source.clone()) {
                    break rx;
                }
                if !source.fast {
                    return None;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            };
            rx.changed().await.ok()?;
            if !*rx.borrow() {
                return None;
            }
            let copy = source.clone();
            tokio::task::spawn_blocking(move || copy.cached())
                .await
                .ok()??
        };
        Some((source.key, source.output, size))
    }
}
