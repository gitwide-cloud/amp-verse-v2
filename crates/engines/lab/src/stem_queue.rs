//! Explicit four-part preparation. Never subscribed to scans or analysis.
#[cfg(not(test))]
use super::four_stems as worker;
use super::*;
use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};

const MAX_SONGS: usize = 10000;
const PARTS: [&str; 4] = ["vocals", "drums", "bass", "melody"];
type R<T> = Result<T, ApiError>;

#[derive(Deserialize, TS)]
#[serde(untagged)]
pub enum StemSelection {
    Song { song_id: String },
    Selection { song_ids: Vec<String> },
    Playlist { playlist_id: String },
}
#[derive(Serialize, TS, Clone, Default)]
pub struct StemJob {
    job: String,
    estimate: bool,
    state: String,
    total: usize,
    done: usize,
    reused: usize,
    failed: usize,
    song_id: Option<String>,
    song_pct: u8,
    #[ts(type = "number")]
    estimated_bytes: u64,
    #[ts(type = "number")]
    duration_ms: u64,
    unknown_duration: usize,
    last_failed_id: Option<String>,
    error: Option<String>,
}
impl StemJob {
    fn finished(&self) -> bool {
        matches!(
            self.state.as_str(),
            "done" | "partial" | "failed" | "cancelled"
        )
    }
}
struct Entry {
    status: watch::Receiver<StemJob>,
    cancel: watch::Sender<bool>,
}
struct Work {
    selection: StemSelection,
    status: watch::Sender<StemJob>,
    cancel: watch::Receiver<bool>,
}
#[derive(Default)]
pub(super) struct Queue {
    history: VecDeque<Entry>,
    runner: Option<(mpsc::Sender<Work>, JoinHandle<()>)>,
}
impl Drop for Queue {
    fn drop(&mut self) {
        if let Some((_, handle)) = &self.runner {
            handle.abort();
        }
    }
}
fn valid(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 512
}
fn valid_ids(ids: &[String]) -> bool {
    !ids.is_empty() && ids.len() <= MAX_SONGS && ids.iter().all(|s| valid(s))
}
impl Queue {
    pub(super) fn request(&mut self, c: &Ctx, m: &str, p: Value) -> R<Value> {
        if m == "stems_status" && p.as_object().is_some_and(|o| o.is_empty()) {
            let jobs: Vec<_> = self
                .history
                .iter()
                .map(|e| e.status.borrow().clone())
                .collect();
            return Ok(json!({"available":worker::available(),"jobs":jobs}));
        }
        if matches!(m, "stems_status" | "stems_cancel") {
            let job = p["job"].as_str().ok_or_else(bad)?;
            let entry = self
                .history
                .iter()
                .find(|e| e.status.borrow().job == job)
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::NotFound,
                        "That stem job is no longer in the queue.",
                    )
                })?;
            if m == "stems_cancel" && !entry.status.borrow().finished() {
                entry.cancel.send_replace(true);
            }
            return Ok(json!(*entry.status.borrow()));
        }
        if !p.as_object().is_some_and(|o| o.len() == 1) {
            return Err(bad());
        }
        let selection: StemSelection = parse(p)?;
        match &selection {
            StemSelection::Song { song_id } if valid(song_id) => (),
            StemSelection::Selection { song_ids } if valid_ids(song_ids) => (),
            StemSelection::Playlist { playlist_id } if valid(playlist_id) => (),
            _ => return Err(bad()),
        }
        let status = StemJob {
            job: id(),
            estimate: m == "stems_estimate",
            state: "queued".into(),
            ..Default::default()
        };
        let (tx, rx) = watch::channel(status.clone());
        let (cancel, signal) = watch::channel(false);
        let (sender, _) = self.runner.get_or_insert_with(|| {
            let (sender, mut inbox) = mpsc::channel::<Work>(16);
            let ctx = c.clone();
            let runner = tokio::spawn(async move {
                while let Some(mut work) = inbox.recv().await {
                    work.execute(&ctx).await;
                }
            });
            (sender, runner)
        });
        sender
            .try_send(Work {
                selection,
                status: tx,
                cancel: signal,
            })
            .map_err(|_| ApiError::new(ErrorCode::Busy, "The stem queue is full."))?;
        if self.history.len() >= 32
            && let Some(i) = self
                .history
                .iter()
                .position(|e| e.status.borrow().finished())
        {
            self.history.remove(i);
        }
        self.history.push_back(Entry { status: rx, cancel });
        Ok(json!(status))
    }
}
async fn ask(c: &Ctx, engine: &str, method: &str, p: Value) -> R<Value> {
    match c.ask(engine, method, p).await {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
async fn songs(c: &Ctx, selection: &StemSelection) -> R<Vec<String>> {
    let mut ids = match selection {
        StemSelection::Song { song_id } => vec![song_id.clone()],
        StemSelection::Selection { song_ids } => song_ids.clone(),
        StemSelection::Playlist { playlist_id } => {
            let mut ids = Vec::new();
            let mut expected = None;
            loop {
                let mut page = ask(
                    c,
                    "playlists",
                    "get",
                    json!({"id":playlist_id,"offset":ids.len(),"limit":256}),
                )
                .await?;
                let total: usize = parse(page["total"].take())?;
                let mut items: Vec<String> = parse(page["song_ids"].take())?;
                if total > MAX_SONGS
                    || expected.is_some_and(|n| n != total)
                    || items.is_empty()
                    || items.len() > 256
                    || ids.len() + items.len() > total
                {
                    return Err(bad());
                }
                expected = Some(total);
                ids.append(&mut items);
                if ids.len() == total {
                    break;
                }
            }
            ids
        }
    };
    if !valid_ids(&ids) {
        return Err(bad());
    }
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(id.clone()));
    Ok(ids)
}
fn emit(c: &Ctx, tx: &watch::Sender<StemJob>, f: impl FnOnce(&mut StemJob)) {
    tx.send_modify(f);
    c.announce("lab.stems", &*tx.borrow());
}
impl Work {
    async fn execute(&mut self, c: &Ctx) {
        let tx = &self.status;
        let cancel = &mut self.cancel;
        if !*cancel.borrow() {
            emit(c, tx, |j| j.state = "resolving".into());
            let result = tokio::select! {
                biased;
                _=cancel.changed()=>None,
                r=songs(c,&self.selection)=>Some(r),
            };
            match result {
                Some(Ok(ids)) => {
                    emit(c, tx, |j| {
                        j.total = ids.len();
                        j.state = if j.estimate {
                            "estimating"
                        } else {
                            "preparing"
                        }
                        .into();
                    });
                    // Leave headroom for other requests under Core's 50/s add-on limit.
                    let mut pace = tokio::time::interval(std::time::Duration::from_millis(25));
                    pace.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    for id in ids {
                        pace.tick().await;
                        if *cancel.borrow() {
                            break;
                        }
                        emit(c, tx, |j| {
                            j.song_id = Some(id.clone());
                            j.song_pct = 0;
                        });
                        let result = one(c, tx, cancel, &id).await;
                        if result.is_err() && *cancel.borrow() {
                            break;
                        }
                        emit(c, tx, |j| {
                            j.done += 1;
                            j.song_pct = 100;
                            if let Err(error) = result {
                                j.failed += 1;
                                j.last_failed_id = Some(id);
                                j.error = Some(error.message);
                            }
                        });
                    }
                }
                Some(Err(e)) => emit(c, tx, |j| {
                    j.state = "failed".into();
                    j.error = Some(e.message);
                }),
                None => (),
            }
        }
        emit(c, tx, |j| {
            j.song_id = None;
            j.state = if *cancel.borrow() && (j.total == 0 || j.done < j.total) {
                "cancelled"
            } else if j.total == j.failed {
                "failed"
            } else if j.failed > 0 {
                "partial"
            } else {
                "done"
            }
            .into();
        });
    }
}
fn valid_parts(stems: &Value) -> bool {
    PARTS.iter().all(|key| {
        stems[key]
            .as_str()
            .is_some_and(|p| Path::new(p).is_absolute())
    })
}
async fn one(
    c: &Ctx,
    tx: &watch::Sender<StemJob>,
    cancel: &mut watch::Receiver<bool>,
    song: &str,
) -> R<()> {
    let source = tokio::select! {
        biased;
        _=cancel.changed()=>return Err(failed()),
        result=ask(c,"library","stem_source",json!({"id":song}))=>result?,
    };
    if valid_parts(&source["stems"]) {
        tx.send_modify(|j| j.reused += 1);
        return Ok(());
    }
    let ms = source["duration_ms"].as_u64().unwrap_or(0);
    tx.send_modify(|j| {
        if ms == 0 {
            j.unknown_duration += 1;
        }
        j.duration_ms = j.duration_ms.saturating_add(ms);
        j.estimated_bytes = j
            .estimated_bytes
            .saturating_add(ms.saturating_mul(768).saturating_add(176));
    });
    if tx.borrow().estimate {
        return Ok(());
    }
    if !worker::available() {
        return Err(ApiError::new(
            ErrorCode::NotImplemented,
            "Install the four-stem worker and model on this device.",
        ));
    }
    let path = PathBuf::from(source["path"].as_str().ok_or_else(bad)?);
    let revision = source["revision"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(bad)?;
    if !path.is_absolute() {
        return Err(bad());
    }
    let base = c.data_dir().join("four-stems");
    fs::create_dir_all(&base).map_err(|_| failed())?;
    if fs::symlink_metadata(&base)
        .map_err(|_| failed())?
        .file_type()
        .is_symlink()
    {
        return Err(failed());
    }
    let target = base.join(id());
    let tmp = tempfile::tempdir_in(&base).map_err(|_| failed())?;
    let progress = |pct: u8| {
        let pct = pct.min(99);
        if pct > tx.borrow().song_pct {
            emit(c, tx, |j| j.song_pct = pct);
        }
    };
    tokio::select! {
        biased;
        _=cancel.changed()=>return Err(failed()),
        result=worker::separate(&path,tmp.path(),ms,progress)=>result?,
    }
    let mut stems = json!({});
    let mut frames = None;
    for name in PARTS {
        let file = format!("{name}.wav");
        let out = tmp.path().join(&file);
        if !fs::symlink_metadata(&out).is_ok_and(|m| m.is_file()) {
            return Err(failed());
        }
        let wav = hound::WavReader::open(out).map_err(|_| failed())?;
        let spec = wav.spec();
        if spec.channels != 2
            || spec.sample_rate != 48000
            || spec.bits_per_sample != 16
            || spec.sample_format != hound::SampleFormat::Int
            || wav.duration() == 0
            || frames.is_some_and(|n| n != wav.duration())
        {
            return Err(failed());
        }
        frames = Some(wav.duration());
        stems[name] = json!(target.join(file));
    }
    if *cancel.borrow() {
        return Err(failed());
    }
    // Once published, let registration finish. A timeout may have committed
    // remotely, so never remove published outputs on an ambiguous failure.
    fs::rename(tmp.path(), &target).map_err(|_| failed())?;
    let registration = ask(
        c,
        "library",
        "register_stems",
        json!({"id":song,"revision":revision,"stems":stems}),
    )
    .await;
    if let Err(e) = registration {
        if matches!(
            e.code,
            ErrorCode::BadParams
                | ErrorCode::Denied
                | ErrorCode::NotInstalled
                | ErrorCode::NotFound
                | ErrorCode::RateLimited
        ) {
            for name in PARTS {
                let _ = fs::remove_file(target.join(format!("{name}.wav")));
            }
            let _ = fs::remove_dir(target);
        }
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod worker {
    use super::*;
    pub fn available() -> bool {
        true
    }
    pub async fn separate(path: &Path, out: &Path, _: u64, mut emit: impl FnMut(u8)) -> R<()> {
        emit(25);
        if path.ends_with("wait") {
            std::future::pending::<()>().await;
        }
        for name in PARTS {
            let mut w = hound::WavWriter::create(
                out.join(format!("{name}.wav")),
                hound::WavSpec {
                    channels: 2,
                    sample_rate: 48000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for _ in 0..96 {
                w.write_sample(11i16).unwrap();
            }
            w.finalize().unwrap();
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    async fn status(q: &mut Queue, c: &Ctx, job: &Value, goal: &str) -> Value {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let j = q
                    .request(c, "stems_status", json!({"job":job["job"]}))
                    .unwrap();
                if j["state"] == goal && (goal != "preparing" || j["song_pct"] == 25) {
                    return j;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap()
    }
    #[tokio::test]
    async fn only_explicit_preparation_publishes() {
        let dir = tempfile::tempdir().unwrap();
        let core = Arc::new(FakeCore::default());
        let c = core.ctx("lab".parse().unwrap(), dir.path().to_owned());
        let mut q = Queue::default();
        assert_eq!(
            q.request(&c, "stems_status", json!({})).unwrap()["jobs"],
            json!([])
        );
        for p in [
            json!({}),
            json!({"song_ids":[]}),
            json!({"song_id":"x","playlist_id":"p"}),
        ] {
            assert!(q.request(&c, "stems_prepare", p).is_err());
        }
        assert!(core.calls.lock().unwrap().is_empty());
        let reply = |method: &str, v| {
            core.replies
                .lock()
                .unwrap()
                .insert(method.into(), Outcome::Ok(v));
        };
        reply("playlists.get", json!({"total":2,"song_ids":["x","x"]}));
        reply(
            "library.stem_source",
            json!({"path":dir.path().join("song"),"revision":"r","duration_ms":1}),
        );
        reply("library.register_stems", json!({}));
        let j = q
            .request(&c, "stems_estimate", json!({"playlist_id":"p"}))
            .unwrap();
        let s = status(&mut q, &c, &j, "done").await;
        assert_eq!(s["total"], 1);
        assert_eq!(s["estimated_bytes"], 944);
        assert!(!dir.path().join("four-stems").exists());
        let j = q
            .request(&c, "stems_prepare", json!({"song_ids":["x","x"]}))
            .unwrap();
        assert_eq!(status(&mut q, &c, &j, "done").await["done"], 1);
        let params = core.calls.lock().unwrap().last().unwrap().params.clone();
        for name in PARTS {
            assert!(Path::new(params["stems"][name].as_str().unwrap()).is_file());
        }
        reply("library.stem_source", params);
        let j = q
            .request(&c, "stems_prepare", json!({"song_id":"x"}))
            .unwrap();
        assert_eq!(status(&mut q, &c, &j, "done").await["reused"], 1);
        reply(
            "library.stem_source",
            json!({"path":dir.path().join("wait"),"revision":"r","duration_ms":1}),
        );
        let j = q
            .request(&c, "stems_prepare", json!({"song_id":"x"}))
            .unwrap();
        status(&mut q, &c, &j, "preparing").await;
        q.request(&c, "stems_cancel", json!({"job":j["job"]}))
            .unwrap();
        status(&mut q, &c, &j, "cancelled").await;
        assert_eq!(
            fs::read_dir(dir.path().join("four-stems")).unwrap().count(),
            1
        );
        assert_eq!(
            core.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.method == "register_stems")
                .count(),
            1
        );
    }
}
