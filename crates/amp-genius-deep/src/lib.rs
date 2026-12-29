#[path = "analysis_chroma.rs"]
mod chroma_engine;
mod grid;
#[path = "analysis_keys.rs"]
mod keys;
mod structure;
#[path = "analysis_key_windows.rs"]
mod windows;
use amp_engine_sdk::*;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
const FFT: usize = 4096;
const RATE: f64 = 11025.;
type Analysis = Result<Value, String>;
struct Job {
    id: String,
    cancel: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<Analysis>,
}
#[derive(Default)]
pub struct Deep {
    job: Option<Job>,
}
impl Drop for Deep {
    fn drop(&mut self) {
        if let Some(j) = self.job.take() {
            j.cancel.store(true, Ordering::Release);
        }
    }
}
fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    Ok(())
}
#[async_trait::async_trait]
impl Engine for Deep {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "deep".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: ["analyze", "cancel"]
                .into_iter()
                .map(|name| {
                    let mut s = MethodSpec::local(name);
                    s.allowed = vec![OriginKind::Engine];
                    s
                })
                .collect(),
            module: Some("library".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec!["library".parse().unwrap()],
            topics: vec![],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn stop(&mut self) {
        if let Some(j) = self.job.take() {
            j.cancel.store(true, Ordering::Release);
            let _ = j.task.await;
        }
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        if !matches!(req.origin,Origin::Engine{engine} if engine.as_str()=="genius") {
            return Outcome::error(ErrorCode::Denied, "Only Genius can run Deep.");
        }
        let Some(id) = req.params["id"].as_str().filter(|id| !id.is_empty()) else {
            return Outcome::error(ErrorCode::BadParams, "Specify a song.");
        };
        if req.method == "cancel" {
            let active = self.job.as_ref().is_some_and(|j| j.id == id);
            if active {
                self.stop().await;
            }
            return Outcome::Ok(json!({"cancelled":active}));
        }
        if req.method != "analyze" {
            return Outcome::error(ErrorCode::NotImplemented, "Unknown method.");
        }
        let pending = Outcome::Ok(json!({"pending":true}));
        if let Some(job) = &self.job {
            if job.id != id {
                return Outcome::error(ErrorCode::Busy, "Deep is analyzing another song.");
            }
            if !job.task.is_finished() {
                return pending;
            }
            let job = self.job.take().unwrap();
            return match job.task.await {
                Ok(Ok(v)) => Outcome::Ok(v),
                Ok(Err(reason)) if reason == "No audible signal." => {
                    Outcome::error(ErrorCode::Failed, reason)
                }
                Ok(Err(reason)) if reason == "Audio unavailable." => {
                    Outcome::error(ErrorCode::NotFound, reason)
                }
                Ok(Err(reason)) if reason == "Cannot decode this track." => {
                    Outcome::error(ErrorCode::Failed, reason)
                }
                _ => Outcome::error(ErrorCode::Failed, "Unable to analyze this audio."),
            };
        }
        let path = if let Some(input) = req.params["input"].as_str() {
            input.to_owned()
        } else {
            match ctx.ask("library", "song", json!({"id":id})).await {
                Outcome::Ok(song) => match song["path"].as_str() {
                    Some(p) => p.to_owned(),
                    None => return Outcome::error(ErrorCode::NotFound, "Audio unavailable."),
                },
                e => return e,
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        #[cfg(not(target_os = "android"))]
        let ctx = ctx.clone();
        self.job = Some(Job {
            id: id.into(),
            cancel,
            task: tokio::task::spawn_blocking(move || {
                #[allow(unused_mut)]
                let mut result = analyze(Path::new(&path), &req.params, &flag)?;
                #[cfg(not(target_os = "android"))]
                scan_lyrics(&ctx, &path, &req.params, &flag, &mut result);
                Ok(result)
            }),
        });
        pending
    }
}
#[cfg(not(target_os = "android"))]
fn scan_lyrics(ctx: &Ctx, path: &str, params: &Value, cancel: &AtomicBool, result: &mut Value) {
    // Only paths resolved through Library. Never transcribe transient analysis uploads.
    if params["scan_lyrics"] != true
        || !params["input"].is_null()
        || !params["quick"]["lyric_matches"].is_null()
    {
        return;
    }
    let runtime = tokio::runtime::Handle::current();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(70);
    let request = json!({"id":params["id"],"path":path});
    while !cancel.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
        let Outcome::Ok(reply) = runtime.block_on(ctx.ask("lab", "song_lyrics", &request)) else {
            return;
        };
        if reply["pending"] != true {
            record_matches(result, &reply);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let _ = runtime.block_on(ctx.ask(
        "lab",
        "song_lyrics",
        json!({"id":params["id"],"path":path,"cancel":true}),
    ));
}
#[cfg(not(target_os = "android"))]
fn record_matches(result: &mut Value, reply: &Value) {
    if let Some(text) = reply["text"].as_str().filter(|s| !s.trim().is_empty()) {
        result["lyric_matches"] = json!(amp_library_data::music_annotations::lyric_matches(text));
    }
}
#[cfg(all(test, not(target_os = "android")))]
#[test]
fn lyric_analysis_only_persists_labels() {
    let mut result = json!({});
    record_matches(&mut result, &json!({"pending":true}));
    record_matches(&mut result, &json!({"text":""}));
    assert_eq!(result, json!({}));
    record_matches(&mut result, &json!({"text":"a song about Aces United"}));
    assert_eq!(result, json!({"lyric_matches":["Primerica"]}));
    record_matches(&mut result, &json!({"text":"no match"}));
    assert_eq!(result, json!({"lyric_matches":[]}));
}
fn decode(path: &Path, cancel: &AtomicBool) -> Result<Vec<f32>, String> {
    use symphonia::{
        core::{audio::SampleBuffer, errors::Error, io::MediaSourceStream, probe::Hint},
        default::get_probe,
    };
    let err = "Cannot decode this track.";
    let source = MediaSourceStream::new(
        Box::new(std::fs::File::open(path).map_err(|_| "Audio unavailable.")?),
        Default::default(),
    );
    let mut reader = get_probe()
        .format(
            &Hint::new(),
            source,
            &Default::default(),
            &Default::default(),
        )
        .map_err(|_| err)?
        .format;
    let track = reader.default_track().ok_or(err)?;
    let id = track.id;
    let mut decoder = amp_pcm::codecs()
        .make(&track.codec_params, &Default::default())
        .map_err(|_| err)?;
    let mut pcm = vec![];
    let mut phase = 0.;
    let mut sum = 0.;
    let mut n = 0.;
    loop {
        check(cancel)?;
        let packet = match reader.next_packet() {
            Ok(p) if p.track_id() == id => p,
            Ok(_) => continue,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            _ => return Err(err.into()),
        };
        let decoded = decoder.decode(&packet).map_err(|_| err)?;
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        if !(1..=8).contains(&channels)
            || !(8000..=384000).contains(&spec.rate)
            || decoded.capacity() > 1048576
        {
            return Err(err.into());
        }
        let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        samples.copy_interleaved_ref(decoded);
        for frame in samples.samples().chunks_exact(channels) {
            let sample = frame.iter().sum::<f32>() / channels as f32;
            if !sample.is_finite() {
                return Err(err.into());
            }
            sum += sample.clamp(-1., 1.);
            n += 1.;
            phase += RATE;
            if phase >= spec.rate as f64 {
                while phase >= spec.rate as f64 {
                    pcm.push(sum / n);
                    phase -= spec.rate as f64;
                }
                sum = 0.;
                n = 0.;
            }
        }
        // Bound peak memory for untrusted media, including all analysis workspaces.
        if pcm.len() > 11025 * 3600 {
            return Err(err.into());
        }
    }
    if pcm.len() < FFT {
        return Err(err.into());
    }
    Ok(pcm)
}
fn analyze(path: &Path, args: &Value, cancel: &AtomicBool) -> Analysis {
    let pcm = decode(path, cancel)?;
    if pcm.iter().all(|x| x.abs() < 0.001) {
        return Err("No audible signal.".into());
    }
    let prior = args["priors"]["bpm"]
        .as_f64()
        .or_else(|| args["quick"]["bpm"].as_f64())
        .filter(|b| (70.0..=180.0).contains(b));
    let grid = grid::track(&pcm, prior, cancel)?;
    structure::analyze(&pcm, grid, args, cancel)
}
#[cfg(test)]
mod tests;
