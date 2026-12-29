use amp_engine_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ts_rs::TS;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the request parameters.")
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "The operation could not be completed.")
}
fn parse<T: serde::de::DeserializeOwned>(p: Value) -> Result<T, ApiError> {
    serde_json::from_value(p).map_err(|_| bad())
}
use std::{
    fs,
    io::{BufWriter, Read, Seek, SeekFrom},
    path::Path,
};
#[cfg(not(target_os = "android"))]
pub mod audiobook;
#[cfg(not(target_os = "android"))]
pub mod document;
mod editor;
#[cfg(not(target_os = "android"))]
mod four_stems;
#[cfg(not(target_os = "android"))]
mod stem_queue;
#[cfg(not(target_os = "android"))]
pub use stem_queue::{StemJob, StemSelection};
#[cfg(not(target_os = "android"))]
mod lyrics;
#[cfg(windows)]
pub mod m4b;
#[cfg(not(target_os = "android"))]
mod make;
mod names;
#[cfg(not(target_os = "android"))]
pub mod narration;
#[cfg(not(target_os = "android"))]
pub mod voices;
pub use names::{RecordingInfo, RecordingSource, Rename};
mod filters;
pub use amp_lab_dsp::deck_filters;
pub use filters::Filters;
pub mod processing;
pub use editor::*;
mod stem_mix;
#[derive(Serialize, TS)]
pub struct IdList(pub Vec<String>);
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct MakeAudiobook {
    pub path: String,
    pub title: String,
    #[ts(optional=nullable)]
    pub author: Option<String>,
    pub voice: String,
    pub speed: f64,
    pub chapters_at_headings: bool,
    pub skip_notes: bool,
}
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct TtsPreview {
    #[ts(optional=nullable)]
    pub path: Option<String>,
    pub voice: String,
    pub speed: f64,
}
#[derive(Serialize, TS)]
pub struct AudiobookQueued {
    pub job: String,
    pub pages: usize,
    pub minutes: f64,
}
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ImportSong {
    pub song: String,
}
#[derive(Deserialize, TS)]
pub struct Samples {
    pub samples: Vec<i16>,
}
#[derive(Serialize, Deserialize, TS)]
pub struct Recording {
    pub recording: String,
}
#[derive(Serialize, TS)]
pub struct Timeline {
    pub frames: u32,
    pub rate: u32,
    pub channels: u16,
    pub peaks: Vec<u16>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Create {
    pub transitions: Vec<String>,
    #[ts(type = "unknown")]
    pub settings_a: Value,
    #[ts(type = "unknown")]
    pub settings_b: Value,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Test {
    pub test: String,
}
#[derive(Deserialize, TS)]
pub struct Vote {
    pub test: String,
    pub choice: String,
}
#[derive(Serialize, Deserialize)]
struct Trial {
    spec: Create,
    swaps: Vec<bool>,
    votes: Vec<String>,
    #[serde(default)]
    heard: u8,
}
type Writer = hound::WavWriter<BufWriter<fs::File>>;
struct Capture {
    id: String,
    tmp: tempfile::NamedTempFile,
    writer: Writer,
}
#[derive(Default)]
pub struct Lab {
    capture: Option<Capture>,
    #[cfg(not(target_os = "android"))]
    books: make::Jobs,
    #[cfg(not(target_os = "android"))]
    lyrics: Option<lyrics::Scan>,
    #[cfg(not(target_os = "android"))]
    stems: stem_queue::Queue,
}
fn id() -> String {
    format!("{:032x}", rand::random::<u128>())
}
fn check(id: &str) -> Result<(), ApiError> {
    if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(bad());
    }
    Ok(())
}
async fn save(ctx: &Ctx, id: &str, t: &Trial) -> Result<(), ApiError> {
    let mut tmp = tempfile::NamedTempFile::new_in(ctx.data_dir()).map_err(|_| failed())?;
    serde_json::to_writer(&mut tmp, t).map_err(|_| failed())?;
    tmp.as_file().sync_all().map_err(|_| failed())?;
    persist_trial(
        tmp.into_temp_path(),
        &ctx.data_dir().join(format!("{id}.json")),
    )
    .await
}

async fn persist_trial(tmp: tempfile::TempPath, path: &Path) -> Result<(), ApiError> {
    // Windows SMB can briefly deny replacement after the prior read closes.
    // Preserve the synced temp file and the previous trial across retries.
    #[cfg(windows)]
    let tmp = {
        let mut pending = tmp;
        for delay in [10, 20, 40, 80, 160] {
            match pending.persist(path) {
                Ok(()) => return Ok(()),
                Err(e) if matches!(e.error.raw_os_error(), Some(5 | 32 | 33)) => {
                    pending = e.path;
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                Err(_) => return Err(failed()),
            }
        }
        pending
    };
    tmp.persist(path).map_err(|_| failed())
}
impl Capture {
    fn new(dir: &Path) -> Result<Self, ApiError> {
        let tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
        let writer = hound::WavWriter::new(
            BufWriter::new(tmp.reopen().map_err(|_| failed())?),
            editor::spec(),
        )
        .map_err(|_| failed())?;
        Ok(Self {
            id: id(),
            tmp,
            writer,
        })
    }
    fn finish(self, dir: &Path, label: names::Label) -> Result<Value, ApiError> {
        let Capture { id, writer, tmp } = self;
        writer.finalize().map_err(|_| failed())?;
        if !wav_has_audio(tmp.path()).map_err(|_| failed())? {
            return Err(bad());
        }
        let path = dir.join(format!("{id}.wav"));
        tmp.as_file().sync_all().map_err(|_| failed())?;
        tmp.persist_noclobber(&path).map_err(|_| failed())?;
        if !wav_has_audio(&path).unwrap_or(false) {
            return Err(ApiError::new(
                ErrorCode::Failed,
                "The recording did not save. Check free space and try again.",
            ));
        }
        names::write(dir, &id, label, false)?;
        Ok(json!(Recording { recording: id }))
    }
}
fn import_song(dir: &Path, path: &Path, label: names::Label) -> Result<Value, ApiError> {
    if !path.is_absolute() || !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(bad());
    }
    let mut cap = Capture::new(dir)?;
    let mut too_long = false;
    amp_pcm::blocks(path, 0., |samples, duration| {
        if duration > 3600. || cap.writer.len() as usize + samples.len() > 3600 * 48000 * 2 {
            too_long = true;
            return Err("Song too long".into());
        }
        for sample in samples {
            cap.writer
                .write_sample((sample * 32767.).round() as i16)
                .map_err(|_| "Write failed")?;
        }
        Ok(())
    })
    .map_err(|_| {
        if too_long {
            ApiError::new(
                ErrorCode::BadParams,
                "Choose a song no longer than 60 minutes.",
            )
        } else {
            failed()
        }
    })?;
    cap.finish(dir, label)
}
impl Lab {
    async fn run(&mut self, m: &str, p: Value, ctx: &Ctx) -> Result<Value, ApiError> {
        let dir = ctx.data_dir();
        fs::create_dir_all(&dir).map_err(|_| failed())?;
        match m {
            "record_start" => {
                if self.capture.is_some() {
                    return Err(ApiError::new(ErrorCode::Busy, "Already recording."));
                }
                let cap = Capture::new(&dir)?;
                let id = cap.id.clone();
                self.capture = Some(cap);
                Ok(json!(Recording { recording: id }))
            }
            "push_pcm" => {
                let samples = parse::<Samples>(p)?.samples;
                if samples.is_empty() || samples.len() > 96000 || !samples.len().is_multiple_of(2) {
                    return Err(bad());
                }
                let cap = self.capture.as_mut().ok_or_else(bad)?;
                if cap.writer.len() > 2_000_000_000 {
                    return Err(failed());
                }
                for s in samples {
                    cap.writer.write_sample(s).map_err(|_| failed())?
                }
                Ok(Value::Null)
            }
            "record_stop" => self
                .capture
                .take()
                .ok_or_else(bad)?
                .finish(&dir, names::mic()),
            "rename" => names::rename(&dir, parse(p)?),
            "import_download" => {
                let path = std::path::PathBuf::from(p["path"].as_str().ok_or_else(bad)?);
                tokio::task::spawn_blocking(move || import_song(&dir, &path, names::song(&p)))
                    .await
                    .map_err(|_| failed())?
            }
            "import_song" => {
                let ImportSong { song } = parse(p)?;
                if song.trim().is_empty() {
                    return Err(bad());
                }
                let data = match ctx.ask("library", "song", json!({"id":song})).await {
                    Outcome::Ok(data) => data,
                    Outcome::Error(e) => return Err(e),
                };
                let path = std::path::PathBuf::from(data["path"].as_str().ok_or_else(failed)?);
                tokio::task::spawn_blocking(move || import_song(&dir, &path, names::song(&data)))
                    .await
                    .map_err(|_| failed())?
            }
            "recordings" | "projects" | "recordings_info" => {
                let suffix = if m == "projects" { ".project" } else { ".wav" };
                let mut list = vec![];
                for entry in fs::read_dir(&dir).map_err(|_| failed())? {
                    let e = entry.map_err(|_| failed())?;
                    if e.file_type().map_err(|_| failed())?.is_file()
                        && let Some(name) =
                            e.file_name().to_str().and_then(|s| s.strip_suffix(suffix))
                        && check(name).is_ok()
                    {
                        list.push(name.to_owned())
                    }
                }
                list.sort();
                if m == "recordings_info" {
                    return tokio::task::spawn_blocking(move || {
                        json!(
                            list.into_iter()
                                .filter_map(|id| names::info(&dir, id))
                                .collect::<Vec<_>>()
                        )
                    })
                    .await
                    .map_err(|_| failed());
                }
                Ok(json!(IdList(list)))
            }
            "timeline" => {
                let rec = parse::<Recording>(p)?.recording;
                check(&rec)?;
                let file = dir.join(format!("{rec}.wav"));
                tokio::task::spawn_blocking(move || {
                    if !fs::symlink_metadata(&file).is_ok_and(|f| f.is_file()) {
                        return Err(bad());
                    }
                    let mut reader = hound::WavReader::open(file).map_err(|_| failed())?;
                    let spec = reader.spec();
                    let frames = reader.duration();
                    let mut peaks = vec![];
                    let width = (reader.len() as usize).div_ceil(2048).max(960);
                    for (i, v) in reader.samples::<i16>().enumerate() {
                        if i % width == 0 {
                            peaks.push(0u16)
                        }
                        peaks[i / width] =
                            peaks[i / width].max(v.map_err(|_| failed())?.unsigned_abs())
                    }
                    Ok(json!(Timeline {
                        frames,
                        rate: spec.sample_rate,
                        channels: spec.channels,
                        peaks
                    }))
                })
                .await
                .map_err(|_| failed())?
            }
            "project_from_stems" | "project_create" | "project_save" | "project_get"
            | "project_split" | "project_render" | "project_read" | "read_audio" | "export_wav" => {
                let method = m.to_owned();
                tokio::task::spawn_blocking(move || editor::edit(&dir, &method, p))
                    .await
                    .map_err(|_| failed())?
            }
            "ab_test_create" => {
                let spec: Create = parse(p)?;
                if spec.transitions.is_empty()
                    || spec.transitions.len() > 256
                    || spec
                        .transitions
                        .iter()
                        .any(|s| s.is_empty() || s.len() > 128)
                {
                    return Err(bad());
                }
                for rec in &spec.transitions {
                    editor::reader(&dir, rec)?;
                }
                for v in [&spec.settings_a, &spec.settings_b] {
                    if !v.is_object() || v.to_string().len() > 65536 {
                        return Err(bad());
                    }
                    let fx = parse::<processing::Processing>(v.clone())?;
                    if fx.stems_changed() {
                        return Err(bad());
                    }
                    fx.validate().map_err(|_| bad())?;
                }
                let swaps = spec.transitions.iter().map(|_| rand::random()).collect();
                let test = id();
                save(
                    ctx,
                    &test,
                    &Trial {
                        spec,
                        swaps,
                        votes: vec![],
                        heard: 0,
                    },
                )
                .await?;
                Ok(json!(Test { test }))
            }
            "ab_test_vote" | "ab_test_results" | "ab_test_audio" => {
                let test = parse::<Test>(p.clone())?.test;
                check(&test)?;
                let file = dir.join(format!("{test}.json"));
                if !fs::symlink_metadata(&file).is_ok_and(|f| f.is_file() && f.len() < 1024 * 1024)
                {
                    return Err(bad());
                }
                let mut t: Trial =
                    serde_json::from_reader(fs::File::open(file).map_err(|_| failed())?)
                        .map_err(|_| failed())?;
                let n = t.spec.transitions.len();
                if t.swaps.len() != n || t.votes.len() > n {
                    return Err(failed());
                }
                if m == "ab_test_audio" {
                    let query = parse::<Audition>(p)?;
                    let index = t.votes.len();
                    let swap = *t.swaps.get(index).ok_or_else(bad)?;
                    let a = match query.choice.as_str() {
                        "a" => true,
                        "b" => false,
                        _ => return Err(bad()),
                    };
                    let fx = parse(if a ^ swap {
                        t.spec.settings_a.clone()
                    } else {
                        t.spec.settings_b.clone()
                    })?;
                    let recording = t.spec.transitions[index].clone();
                    let audio = tokio::task::spawn_blocking(move || {
                        editor::pcm(&dir, &recording, query.offset, fx)
                    })
                    .await
                    .map_err(|_| failed())??;
                    let bit = if a { 1 } else { 2 };
                    if t.heard & bit == 0 {
                        t.heard |= bit;
                        save(ctx, &test, &t).await?;
                    }
                    return Ok(audio);
                }
                if m == "ab_test_vote" {
                    if t.heard != 3 {
                        return Err(bad());
                    }
                    t.heard = 0;
                    let vote = parse::<Vote>(p)?;
                    let swap = *t.swaps.get(t.votes.len()).ok_or_else(bad)?;
                    let a = match vote.choice.as_str() {
                        "a" => true,
                        "b" => false,
                        _ => return Err(bad()),
                    };
                    t.votes.push(if a ^ swap { "a" } else { "b" }.into());
                    save(ctx, &test, &t).await?;
                }
                if t.votes.len() < n || m == "ab_test_vote" {
                    return Ok(
                        json!({"completed":t.votes.len(),"total":n,"next":t.spec.transitions.get(t.votes.len())}),
                    );
                }
                Ok(
                    json!({"completed":n,"total":n,"votes":t.votes,"transitions":t.spec.transitions,"settings_a":t.spec.settings_a,"settings_b":t.spec.settings_b}),
                )
            }
            _ => Err(bad()),
        }
    }
}

#[async_trait::async_trait]
impl Engine for Lab {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "lab".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: vec![
                MethodSpec {
                    allowed: vec![OriginKind::LocalUi, OriginKind::Engine],
                    ..MethodSpec::local("filters")
                },
                #[cfg(not(target_os = "android"))]
                MethodSpec::local("tts_voices"),
                #[cfg(not(target_os = "android"))]
                MethodSpec {
                    allowed: vec![OriginKind::Engine],
                    ..MethodSpec::local("song_lyrics")
                },
                #[cfg(not(target_os = "android"))]
                MethodSpec {
                    timeout_ms: 360000,
                    ..MethodSpec::local("tts_preview")
                },
                #[cfg(not(target_os = "android"))]
                MethodSpec {
                    timeout_ms: 360000,
                    ..MethodSpec::local("make_audiobook")
                },
                #[cfg(not(target_os = "android"))]
                MethodSpec::local("cancel"),
                #[cfg(not(target_os = "android"))]
                MethodSpec::local("stems_estimate"),
                #[cfg(not(target_os = "android"))]
                MethodSpec::local("stems_prepare"),
                #[cfg(not(target_os = "android"))]
                MethodSpec::local("stems_status"),
                #[cfg(not(target_os = "android"))]
                MethodSpec::local("stems_cancel"),
                MethodSpec::local("record_start"),
                MethodSpec::local("push_pcm"),
                MethodSpec::local("record_stop"),
                MethodSpec {
                    timeout_ms: 120000,
                    ..MethodSpec::local("import_song")
                },
                MethodSpec {
                    timeout_ms: 120000,
                    ..MethodSpec::local("import_download")
                },
                MethodSpec::local("recordings"),
                MethodSpec::local("recordings_info"),
                MethodSpec::local("rename"),
                MethodSpec::local("projects"),
                MethodSpec {
                    timeout_ms: 60000,
                    ..MethodSpec::local("timeline")
                },
                MethodSpec::local("project_from_stems"),
                MethodSpec::local("project_create"),
                MethodSpec::local("project_get"),
                MethodSpec::local("project_save"),
                MethodSpec::local("project_split"),
                MethodSpec {
                    timeout_ms: 60000,
                    ..MethodSpec::local("project_render")
                },
                MethodSpec::local("project_read"),
                MethodSpec::local("read_audio"),
                MethodSpec::local("export_wav"),
                MethodSpec::local("ab_test_audio"),
                MethodSpec::local("ab_test_create"),
                MethodSpec::local("ab_test_vote"),
                MethodSpec::local("ab_test_results"),
            ],
            topics: vec![
                #[cfg(not(target_os = "android"))]
                "lab.job".into(),
                #[cfg(not(target_os = "android"))]
                "lab.stems".into(),
            ],
            module: Some("lab".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec!["lab.filters".parse().unwrap()],
        }
    }
    async fn start(&mut self, _ctx: Ctx) -> Result<(), ApiError> {
        #[cfg(windows)]
        self.books.resume(_ctx);
        Ok(())
    }
    async fn handle(&mut self, r: Request, ctx: &Ctx) -> Outcome {
        #[cfg(not(target_os = "android"))]
        if r.method == "song_lyrics" {
            if !matches!(&r.origin,Origin::Engine{engine} if engine.as_str()=="deep") {
                return Outcome::error(
                    ErrorCode::Denied,
                    "Only Deep can request lyric recognition.",
                );
            }
            return match lyrics::poll(&mut self.lyrics, ctx, &r.params).await {
                Ok(v) => Outcome::Ok(v),
                Err(e) => Outcome::Error(e),
            };
        }
        #[cfg(not(target_os = "android"))]
        if matches!(
            r.method.as_str(),
            "make_audiobook" | "tts_preview" | "tts_voices" | "cancel"
        ) {
            return match self.books.request(ctx, &r.method, r.params).await {
                Ok(data) => Outcome::Ok(data),
                Err(e) => Outcome::Error(e),
            };
        }
        #[cfg(not(target_os = "android"))]
        if matches!(
            r.method.as_str(),
            "stems_prepare" | "stems_estimate" | "stems_cancel" | "stems_status"
        ) {
            return match self.stems.request(ctx, &r.method, r.params) {
                Ok(v) => Outcome::Ok(v),
                Err(e) => Outcome::Error(e),
            };
        }
        if r.method == "filters" {
            if !matches!(r.origin, Origin::LocalUi)
                && !matches!(&r.origin,Origin::Engine{engine} if engine.as_str()=="dj")
            {
                return Outcome::error(ErrorCode::Denied, "Only DJ may request Lab filters.");
            }
            return ctx.ask("lab.filters", "list", json!({})).await;
        }
        if matches!(r.method.as_str(), "project_render" | "project_read") {
            return ctx
                .ask(
                    "lab.filters",
                    if r.method == "project_read" {
                        "preview"
                    } else {
                        "render"
                    },
                    json!({"dir":ctx.data_dir(),"render":r.params}),
                )
                .await;
        }
        match self.run(&r.method, r.params, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        #[cfg(not(target_os = "android"))]
        {
            self.lyrics = None;
            self.books = Default::default();
            self.stems = Default::default();
        }
    }
}
#[cfg(test)]
mod tests;
fn wav_has_audio(path: &Path) -> std::io::Result<bool> {
    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    let mut header = [0u8; 12];
    if length < 12 {
        return Ok(false);
    }
    file.read_exact(&mut header)?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Ok(false);
    }
    let declared = u64::from(u32::from_le_bytes(header[4..8].try_into().unwrap())) + 8;
    if declared < 12 || declared > length {
        return Ok(false);
    }
    let length = declared;
    let mut offset = 12u64;
    let mut block_align = None;
    for _ in 0..128 {
        if offset.checked_add(8).is_none_or(|end| end > length) {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut chunk = [0u8; 8];
        file.read_exact(&mut chunk)?;
        let size = u32::from_le_bytes(chunk[4..].try_into().unwrap()) as u64;
        let start = offset + 8;
        let Some(end) = start.checked_add(size).filter(|end| *end <= length) else {
            return Ok(false);
        };
        if &chunk[..4] == b"fmt " {
            if size < 16 {
                return Ok(false);
            }
            let mut format = [0u8; 16];
            file.read_exact(&mut format)?;
            let encoding = u16::from_le_bytes(format[..2].try_into().unwrap());
            let channels = u16::from_le_bytes(format[2..4].try_into().unwrap());
            let rate = u32::from_le_bytes(format[4..8].try_into().unwrap());
            let align = u16::from_le_bytes(format[12..14].try_into().unwrap());
            let bits = u16::from_le_bytes(format[14..16].try_into().unwrap());
            if !matches!(encoding, 1 | 0xfffe) || (channels, rate, bits, align) != (2, 48000, 16, 4)
            {
                return Ok(false);
            }
            block_align = Some(u64::from(align));
        } else if &chunk[..4] == b"data" {
            return Ok(block_align.is_some_and(|align| size >= align && size.is_multiple_of(align)));
        }
        offset = end + size % 2;
    }
    Ok(false)
}
