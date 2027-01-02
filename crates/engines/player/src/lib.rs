use amp_pcm as decode;
mod ads;
mod book;
mod cast_tap;
pub mod dsp;
mod episode;
mod memory;
mod paired;
mod voice;
use amp_output as output;
mod outside;
pub mod wire;
use amp_engine_sdk::*;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use wire::*;

const RATE: usize = 48_000;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the player parameters.")
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "Audio could not be opened.")
}
fn parse<T: DeserializeOwned>(v: Value) -> Result<T, ApiError> {
    serde_json::from_value(v).map_err(|_| bad())
}

async fn advance_stream(
    ctx: Ctx,
    params: Value,
    mixer: Arc<Mutex<Mixer>>,
    deadline: tokio::time::Instant,
) {
    for delay in [0, 500, 1500] {
        if delay != 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        if mixer.lock().unwrap().advance_deadline != Some(deadline) {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        let request = ctx.ask("player", "advance_stream", &params);
        match tokio::time::timeout_at(deadline, request).await {
            Ok(Outcome::Ok(_)) => return,
            Ok(Outcome::Error(e))
                if matches!(
                    e.code,
                    ErrorCode::Busy
                        | ErrorCode::Timeout
                        | ErrorCode::Failed
                        | ErrorCode::RateLimited
                ) => {}
            _ => break,
        }
    }
    let mut m = mixer.lock().unwrap();
    if let Some((next, active)) = m.pending_advance(&params)
        && active == deadline
    {
        m.reset();
        m.index = next;
        m.changed(&ctx, false);
    }
}

fn cache_dir(ctx: &Ctx) -> std::path::PathBuf {
    let dir = ctx.data_dir();
    std::fs::read_to_string(dir.join("cache-folder"))
        .ok()
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| dir.join("cache"))
}

fn cache_folder(ctx: &Ctx, params: Value) -> Result<Value, ApiError> {
    use std::io::Write;
    let dir = ctx.data_dir();
    let default = dir.join("cache");
    if let Some(value) = params.as_object().ok_or_else(bad)?.get("path") {
        let name = value.as_str().ok_or_else(bad)?.trim();
        let mut path = std::path::PathBuf::from(name);
        let unavailable = |_| {
            ApiError::new(
                ErrorCode::Failed,
                "Choose a writable folder on this device.",
            )
        };
        if !path.is_absolute() {
            if name.len() > 64
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b" _-".contains(&c))
            {
                return Err(bad());
            }
            path = default.join(name);
            std::fs::create_dir_all(&path).map_err(unavailable)?;
        }
        tempfile::tempfile_in(&path).map_err(unavailable)?;
        std::fs::create_dir_all(&dir).map_err(unavailable)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(unavailable)?;
        if path != default {
            file.write_all(path.to_str().ok_or_else(bad)?.as_bytes())
                .map_err(unavailable)?;
        }
        file.persist(dir.join("cache-folder"))
            .map_err(|e| unavailable(e.error))?;
    }
    let path = cache_dir(ctx);
    Ok(json!({"path":path, "custom":path != default}))
}

struct Clip {
    samples: Vec<f32>,
    lufs: Option<f64>,
}
impl Clip {
    fn frames(&self) -> usize {
        self.samples.len() / 2
    }
    fn gain(&self, settings: &Settings) -> f32 {
        if settings.on {
            dsp::gain(self.lufs, settings.target_lufs)
        } else {
            1.
        }
    }
}
async fn load(ctx: &Ctx, id: &str) -> Result<Clip, ApiError> {
    let response = ctx.ask("library", "song", json!({"id":id})).await;
    let result = match response {
        Outcome::Ok(song) => song,
        Outcome::Error(e) => return Err(e),
    };
    let path = std::path::PathBuf::from(result["path"].as_str().ok_or_else(failed)?);
    tokio::task::spawn_blocking(move || {
        let samples = decode::decode(&path).map_err(|_| failed())?;
        if samples.len() < 2 {
            return Err(failed());
        }
        let lufs = dsp::measure(&samples);
        Ok(Clip { samples, lufs })
    })
    .await
    .map_err(|_| failed())?
}
#[derive(Clone, Copy)]
enum Sleep {
    Time(std::time::SystemTime),
    Chapter(usize),
}
struct Mixer {
    rolling: paired::Rolling,
    tap: Option<cast_tap::Tap>,
    ads: ads::Schedule,
    sleep: Option<Sleep>,
    list: Option<String>,
    smart: bool,
    preview: Option<outside::Preview>,
    file: Option<Value>,
    ids: Vec<String>,
    index: usize,
    status: Status,
    frame: usize,
    current: Option<Clip>,
    part: StemPart,
    episode: Option<episode::Stream>,
    next: Option<Clip>,
    retired: Option<Clip>,
    settings: Settings,
    limiter: dsp::LookaheadLimiter,
    advance_deadline: Option<tokio::time::Instant>,
    dirty: bool,
    drain: usize,
}
impl Default for Mixer {
    fn default() -> Self {
        Self {
            tap: None,
            rolling: Default::default(),
            list: None,
            smart: false,
            preview: None,
            file: None,
            ids: vec![],
            index: 0,
            status: Status::Stopped,
            frame: 0,
            current: None,
            part: StemPart::Original,
            episode: None,
            next: None,
            retired: None,
            ads: ads::Schedule::default(),
            sleep: None,
            settings: Settings::default(),
            limiter: dsp::LookaheadLimiter::new(RATE as u32),
            advance_deadline: None,
            dirty: false,
            drain: 0,
        }
    }
}
impl Mixer {
    fn book(&self) -> Option<&Arc<book::Book>> {
        self.episode.as_ref()?.book.as_ref()
    }
    fn state_json(&self) -> Value {
        let mut state = json!(self.state());
        state["sleep"] = match self.sleep {
            None => Value::Null,
            Some(Sleep::Chapter(_)) => json!({"chapter_end":true}),
            Some(Sleep::Time(t)) => {
                json!({"ends_at":t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()})
            }
        };
        if let Some(book) = self.book() {
            state["book"] = book.label(self.position().seconds);
        }
        state
    }
    fn checkpoint(&self, ctx: &Ctx) {
        if let Some(book) = self.book() {
            book.save(ctx, self.position().seconds)
        }
    }
    fn successor(&self) -> Option<usize> {
        if self.ids.is_empty() {
            return None;
        }
        if self.settings.repeat == Repeat::One {
            return Some(self.index);
        }
        if self.index + 1 < self.ids.len() {
            return Some(self.index + 1);
        }
        (self.settings.repeat == Repeat::All || self.smart).then_some(0)
    }
    fn pending_advance(&self, params: &Value) -> Option<(usize, tokio::time::Instant)> {
        // Queue edits can shift the finished song. Resolve its successor at dispatch.
        let (song, next) = self.stream_boundary()?;
        (params["song"] == song).then_some((next, self.advance_deadline?))
    }
    fn stream_boundary(&self) -> Option<(&str, usize)> {
        if self.status != Status::Stopped {
            return None;
        }
        let id = self.ids.get(self.index)?;
        let next = self.successor()?;
        if let Some(s) = &self.episode {
            if s.interrupted() || !id.starts_with("server:") || s.request.episode != *id {
                return None;
            }
        } else if !self.ids.get(next)?.starts_with("server:")
            || self
                .current
                .as_ref()
                .is_none_or(|c| self.frame < c.frames())
        {
            return None;
        }
        Some((id, next))
    }
    fn shuffle_on_load(&mut self, whole: bool, rng: &mut impl rand::Rng) {
        if self.ids.is_empty() || !self.settings.shuffle {
            return;
        }
        if self.smart {
            if whole {
                let i = rng.gen_range(0..self.ids.len());
                self.ids[..=i].rotate_right(1);
            }
            return;
        }
        // Keep an explicitly selected track in place. Move every other eligible slot once per load.
        let start = if whole { 0 } else { self.index + 1 };
        for i in (start + 1..self.ids.len()).rev() {
            self.ids.swap(i, rng.gen_range(start..i));
        }
    }
    fn state(&self) -> State {
        State {
            shuffle: self.settings.shuffle,
            repeat: self.settings.repeat,
            repeat_all_available: !self.smart,
            state: self.status,
            part: self.part,
            song: self
                .episode
                .as_ref()
                .map(|s| s.request.episode.clone())
                .or_else(|| self.ids.get(self.index).cloned()),
            queue_index: (self
                .episode
                .as_ref()
                .is_none_or(|s| s.request.episode.starts_with("server:"))
                && !self.ids.is_empty())
            .then_some(self.index),
        }
    }
    fn queue(&self) -> Queue {
        Queue {
            ids: self.ids.clone(),
            start: (!self.ids.is_empty()).then_some(self.index),
        }
    }
    fn position(&self) -> Position {
        Position {
            seconds: self.frame as f64 / RATE as f64,
            duration: self.episode.as_ref().map_or_else(
                || self.current.as_ref().map_or(0, Clip::frames) as f64 / RATE as f64,
                |s| s.duration,
            ),
        }
    }
    fn reset(&mut self) {
        self.advance_deadline = None;
        self.ads.reset();
        self.sleep = None;
        self.preview = None;
        self.file = None;
        self.current = None;
        self.part = StemPart::Original;
        self.episode = None;
        self.next = None;
        self.status = Status::Stopped;
        self.rewind(0);
    }
    fn rewind(&mut self, frame: usize) {
        self.frame = frame;
        self.drain = 0;
        self.limiter = dsp::LookaheadLimiter::new(RATE as u32);
    }
    fn render(&mut self, out: &mut [f32]) {
        out.fill(0.);
        if self.render_preview(out) {
            return;
        }
        if self.status != Status::Playing {
            return;
        }
        let mut gain = self.current.as_ref().map_or(1., |c| c.gain(&self.settings));
        let next_gain = self.next.as_ref().map_or(1., |c| c.gain(&self.settings));
        let fade = (self.settings.crossfade * RATE as f64).round() as usize;
        for frame in out.as_chunks_mut::<2>().0 {
            if matches!(self.sleep,Some(Sleep::Chapter(at)) if self.frame>=at) {
                self.sleep = None;
                self.status = Status::Paused;
                self.dirty = true;
                break;
            }
            if let Some(stream) = &mut self.episode {
                use tokio::sync::mpsc::error::TryRecvError;
                self.ads.advance(stream, &mut self.frame);
                let pair = match stream.pull() {
                    Ok(pair) => {
                        self.frame = stream.position();
                        pair
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        if self.drain == self.limiter.latency() {
                            self.status = Status::Stopped;
                            self.dirty = true;
                            break;
                        }
                        self.drain += 1;
                        [0.; 2]
                    }
                };
                frame.copy_from_slice(
                    &self
                        .limiter
                        .process(pair.map(|s| s * self.settings.volume))
                        .map(dsp::limit),
                );
                continue;
            }
            let Some(c) = &self.current else { break };
            if self.frame >= c.frames() {
                if self.drain == self.limiter.latency() {
                    self.status = Status::Stopped;
                    self.dirty = true;
                    break;
                }
                frame.copy_from_slice(&self.limiter.process([0.; 2]));
                self.drain += 1;
                continue;
            }
            let remaining = c.frames() - self.frame;
            let overlap = self.next.as_ref().map_or(0, |n| {
                fade.min(c.frames()).min(n.frames().saturating_sub(1))
            });
            let mut pair = [c.samples[self.frame * 2], c.samples[self.frame * 2 + 1]];
            if self.part != StemPart::Original {
                let vocal = decode::live::vocal(&c.samples, self.frame);
                pair = if self.part == StemPart::Vocals {
                    [vocal; 2]
                } else {
                    pair.map(|s| s - vocal)
                };
            }
            pair = pair.map(|s| s * gain);
            if remaining <= overlap
                && let Some(next) = &self.next
            {
                let elapsed = overlap - remaining;
                let (a, b) = dsp::fade(elapsed, overlap);
                for (ch, s) in pair.iter_mut().enumerate() {
                    *s = *s * a + next.samples[2 * elapsed + ch] * next_gain * b
                }
            }
            frame.copy_from_slice(
                &self
                    .limiter
                    .process(pair.map(|s| s * self.settings.volume))
                    .map(dsp::limit),
            );
            self.frame += 1;
            if remaining == 1 && self.successor() == Some(self.index) {
                self.frame = 0;
                self.dirty = true;
            } else if remaining == 1 && self.next.is_some() {
                self.retired = self.current.take();
                self.current = self.next.take();
                self.part = StemPart::Original;
                self.index = self.successor().unwrap_or(self.index);
                self.frame = overlap;
                gain = next_gain;
                self.dirty = true;
            }
        }
        if let Some(tap) = &self.tap {
            tap.capture(out);
        }
    }
    fn changed(&mut self, ctx: &Ctx, queue: bool) {
        if self.status == Status::Stopped && self.stream_boundary().is_none() {
            self.advance_deadline = None;
            self.rolling = paired::Rolling::default();
        } else {
            self.rolling.sync(
                ctx,
                &self.ids,
                self.index,
                self.settings.repeat == Repeat::All || self.smart,
                &self.status,
            );
        }
        self.dirty = false;
        if queue {
            ctx.announce("player.queue", self.queue())
        }
        ctx.announce("player.state", self.report());
    }
}
#[derive(Default)]
pub struct Player {
    decks: paired::Rolling,
    deck_scope: Option<String>,
    memory: memory::Memory,
    mixer: Arc<Mutex<Mixer>>,
    output: Option<Arc<Mutex<output::Output>>>,
    active: String,
    tick: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for Player {
    fn drop(&mut self) {
        if let Some(t) = self.tick.take() {
            t.abort()
        }
    }
}
impl Player {
    fn build(id: &str, mixer: Arc<Mutex<Mixer>>) -> Result<output::Output, ApiError> {
        output::open(id, move |out| match mixer.try_lock() {
            Ok(mut m) => m.render(out),
            Err(_) => out.fill(0.),
        })
        .map_err(|_| failed())
    }
    fn open(&mut self, id: &str) -> Result<(), ApiError> {
        let active = if matches!(id, "null" | "default") {
            id.to_owned()
        } else {
            output::scan().route(id).to_owned()
        };
        let device = Self::build(&active, self.mixer.clone())?;
        self.active = active;
        self.output = Some(Arc::new(Mutex::new(device)));
        Ok(())
    }
    fn watch(&mut self, ctx: Ctx) {
        if let Some(t) = self.tick.take() {
            t.abort()
        }
        let mixer = self.mixer.clone();
        let output = Arc::downgrade(self.output.as_ref().unwrap());
        let mut active = self.active.clone();
        self.tick = Some(tokio::spawn(async move {
            let monitor = if active == "null" {
                None
            } else {
                output::Monitor::start()
            };
            let mut previous = None;
            let mut retry = None;
            let mut interval = tokio::time::interval(Duration::from_millis(250));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut chapter_end = None;
            let mut last_save = tokio::time::Instant::now();
            let mut pending = None;
            loop {
                interval.tick().await;
                let Some(device) = output.upgrade() else {
                    break;
                };
                let broken = device.lock().unwrap().failed();
                if let Some(devices) = monitor.as_ref().and_then(output::Monitor::changed) {
                    let pin = mixer.lock().unwrap().settings.device_id.clone();
                    let next = devices.route(&pin).to_owned();
                    let moved = previous.as_ref().is_some_and(|old: &output::Devices| {
                        old.system != devices.system || old.generation != devices.generation
                    });
                    previous = Some(devices);
                    if next != active || (moved && next == "default") {
                        retry = Some(next);
                    }
                }
                if broken && retry.is_none() {
                    retry = Some(active.clone());
                }
                if let Some(next) = retry.as_ref() {
                    let target = next.clone();
                    let shared = mixer.clone();
                    if let Ok(Ok(replacement)) =
                        tokio::task::spawn_blocking(move || Self::build(&target, shared)).await
                    {
                        *device.lock().unwrap() = replacement;
                        ctx.announce("player.output_changed",json!({"from":active,"to":next,"reason":output::Devices::reason(&active,next)}));
                        active = next.clone();
                        retry = None;
                    }
                }
                drop(device);
                let mut m = mixer.lock().unwrap();
                m.retired = None;
                m.preview_tick(&ctx);
                if matches!(m.sleep,Some(Sleep::Time(at)) if std::time::SystemTime::now()>=at) {
                    m.sleep = None;
                    if m.status == Status::Playing {
                        m.status = Status::Paused
                    }
                    m.dirty = true;
                }
                let boundary = m.book().map(|b| b.chapter_end(m.position().seconds));
                if chapter_end.is_some() && boundary != chapter_end {
                    m.dirty = true;
                }
                chapter_end = boundary;
                if m.dirty {
                    if m.advance_deadline.is_none()
                        && let Some((song, _)) = m.stream_boundary()
                    {
                        let params = json!({"song":song});
                        // Android holds its foreground service for 65 seconds across a handoff.
                        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
                        m.advance_deadline = Some(deadline);
                        tokio::spawn(advance_stream(ctx.clone(), params, mixer.clone(), deadline));
                    }
                    if m.status != Status::Playing {
                        m.checkpoint(&ctx);
                    }
                    m.changed(&ctx, false)
                }
                if m.status != Status::Playing {
                    continue;
                }
                ctx.announce("player.position", m.position());
                if m.book().is_some() && last_save.elapsed() >= Duration::from_secs(10) {
                    m.checkpoint(&ctx);
                    last_save = tokio::time::Instant::now();
                }
                if m.episode.is_some() {
                    m.check_ads(&ctx, &mixer);
                    continue;
                }
                let want = m
                    .successor()
                    .filter(|&i| i != m.index)
                    .and_then(|i| m.ids.get(i))
                    .cloned();
                if let Some(id) = want.as_ref()
                    && !id.starts_with("server:")
                    && m.next.is_none()
                    && pending.as_ref() != Some(id)
                {
                    pending = want.clone();
                    let mixer = mixer.clone();
                    let ctx = ctx.clone();
                    let id = id.clone();
                    tokio::spawn(async move {
                        if let Ok(clip) = load(&ctx, &id).await {
                            let mut m = mixer.lock().unwrap();
                            if m.successor()
                                .filter(|&i| i != m.index)
                                .and_then(|i| m.ids.get(i))
                                == Some(&id)
                                && m.current.is_some()
                            {
                                m.next = Some(clip)
                            }
                        }
                    });
                }
                if m.next.is_some() || want.is_none() {
                    pending = None
                }
            }
        }));
    }
    async fn play(
        &mut self,
        ctx: &Ctx,
        mut p: Play,
        insert_request: bool,
        seconds: f64,
        backwards: bool,
    ) -> Result<Value, ApiError> {
        let (mut index, len, wrap) = {
            let m = self.mixer.lock().unwrap();
            (
                p.queue_index.unwrap_or(m.index),
                m.ids.len(),
                m.settings.repeat == Repeat::All || m.smart,
            )
        };
        let mut attempts = 0;
        loop {
            let queued = p.song.is_none();
            let Err(e) = self.play_one(ctx, p, insert_request, seconds).await else {
                return Ok(Value::Null);
            };
            attempts += 1;
            if !queued
                || e.code != ErrorCode::NotFound
                || attempts >= len
                || !self
                    .mixer
                    .lock()
                    .unwrap()
                    .ids
                    .get(index)
                    .is_some_and(|id| id.starts_with("server:"))
            {
                return Err(e);
            }
            index = match (backwards, index) {
                (true, 0) if wrap => len - 1,
                (true, 0) => return Err(e),
                (true, i) => i - 1,
                (false, i) if i + 1 < len => i + 1,
                (false, _) if wrap => 0,
                _ => return Err(e),
            };
            p = Play {
                song: None,
                queue_index: Some(index),
            };
        }
    }

    async fn play_one(
        &mut self,
        ctx: &Ctx,
        p: Play,
        insert_request: bool,
        seconds: f64,
    ) -> Result<Value, ApiError> {
        if seconds > 0. && p.song.is_none() {
            return Err(bad());
        }
        if p.song.is_none() && p.queue_index.is_none() {
            let mut m = self.mixer.lock().unwrap();
            if m.episode.is_some() && m.status != Status::Stopped {
                m.status = Status::Playing;
                m.changed(ctx, false);
                return Ok(Value::Null);
            }
        }
        if p.song.is_some() && p.queue_index.is_some() {
            return Err(bad());
        }
        let (index, id, resume, device) = {
            let m = self.mixer.lock().unwrap();
            let index = p.queue_index.unwrap_or(m.index);
            let id = p
                .song
                .clone()
                .or_else(|| m.ids.get(index).cloned())
                .ok_or_else(bad)?;
            (
                index,
                id,
                p.song.is_none()
                    && p.queue_index.is_none()
                    && m.current.is_some()
                    && m.status != Status::Stopped,
                m.settings.device_id.clone(),
            )
        };
        let remote = if !resume && id.starts_with("server:") {
            let (cache, position) = {
                let mut m = self.mixer.lock().unwrap();
                let resume_interrupted = p.song.is_none()
                    && p.queue_index.is_none()
                    && m.episode
                        .as_ref()
                        .is_some_and(|s| s.request.episode == id && s.interrupted());
                (
                    m.rolling.focus(&id),
                    if resume_interrupted {
                        m.position().seconds
                    } else {
                        seconds
                    },
                )
            };
            Some(episode::Stream::open_cached(ctx, id.clone(), position, cache).await?)
        } else {
            None
        };
        let clip = if resume || remote.is_some() {
            None
        } else {
            let clip = load(ctx, &id).await?;
            if seconds > 0. && (seconds * RATE as f64).round() >= clip.frames() as f64 {
                return Err(bad());
            }
            Some(clip)
        };
        if self
            .output
            .as_ref()
            .is_none_or(|d| d.lock().unwrap().failed())
        {
            self.open(&device)?
        }
        let replace = p.song.is_some();
        if clip.is_some() || remote.is_some() {
            self.remember(Some(PlaybackOwner::Music));
        }
        {
            let mut m = self.mixer.lock().unwrap();
            if clip.is_some() || remote.is_some() {
                m.reset();
                if replace && insert_request {
                    let at = (m.index + 1).min(m.ids.len());
                    m.ids.insert(at, id);
                    m.index = at;
                } else if replace {
                    m.list = None;
                    m.smart = false;
                    m.ids = vec![id];
                    m.index = 0
                } else {
                    m.index = index
                }
                m.current = clip;
                m.frame = remote.as_ref().map_or_else(
                    || (seconds * RATE as f64).round() as usize,
                    episode::Stream::position,
                );
                m.episode = remote;
            }
            m.status = Status::Playing;
            m.changed(ctx, replace);
        }
        self.watch(ctx.clone());
        Ok(Value::Null)
    }
    fn remote_only(name: &str) -> bool {
        matches!(
            name,
            "state"
                | "settings"
                | "position"
                | "queue"
                | "pause"
                | "stop"
                | "next"
                | "previous"
                | "seek"
                | "set_volume"
        )
    }
    fn set_stem(&mut self, ctx: &Ctx, part: StemPart) -> Result<Value, ApiError> {
        let mut m = self.mixer.lock().unwrap();
        if m.current.is_none() || m.episode.is_some() || m.status == Status::Stopped {
            return Err(bad());
        }
        if m.part != part {
            m.part = part;
            m.changed(ctx, false);
        }
        Ok(Value::Null)
    }
    async fn run(&mut self, req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
        if let Origin::Engine { engine } = &req.origin
            && engine.as_str() != "remote"
            && !(matches!(engine.as_str(), "library" | "genius") && req.method == "state")
            && Self::remote_only(&req.method)
        {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "Only Remote may use this playback control.",
            ));
        }
        let p = req.params;
        let name = req.method.as_str();
        if name == "cast_tap" {
            if !matches!(&req.origin, Origin::Engine{engine} if engine.as_str()=="cast") {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Only Cast may tap the player output.",
                ));
            }
            let enabled = p["enabled"].as_bool().ok_or_else(bad)?;
            let mut m = self.mixer.lock().unwrap();
            if enabled {
                m.tap
                    .get_or_insert_with(|| cast_tap::Tap::start(ctx.clone()));
            } else {
                m.tap = None;
            }
            return Ok(Value::Null);
        }
        if name == "set_stream_quality" {
            if !matches!(req.origin, Origin::LocalUi) {
                return Err(ApiError::new(ErrorCode::Denied, "Stream quality is local."));
            }
            let low_bandwidth = p["low_bandwidth"].as_bool().ok_or_else(bad)?;
            let mut s = self.mixer.lock().unwrap().settings.clone();
            if s.low_bandwidth != low_bandwidth {
                s.low_bandwidth = low_bandwidth;
                ctx.settings().set(json!(s))?;
                let mut mixer = self.mixer.lock().unwrap();
                mixer.settings.low_bandwidth = low_bandwidth;
                // Readers already playing keep their pinned bytes. Future readers
                // and the five-track lookahead must not reuse the old variant.
                mixer.rolling = paired::Rolling::default();
                mixer.changed(ctx, false);
            }
            return Ok(Value::Null);
        }
        if name == "cache_folder" {
            if !matches!(req.origin, Origin::LocalUi) {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Cache settings are local.",
                ));
            }
            return cache_folder(ctx, p);
        }
        if name == "network_changed" && matches!(req.origin, Origin::LocalUi) {
            self.mixer.lock().unwrap().rolling.network_changed(ctx);
            self.decks.network_changed(ctx);
            return Ok(Value::Null);
        }
        if name == "memory" || name == "restore" {
            if !matches!(req.origin, Origin::LocalUi) {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Playback memory is local.",
                ));
            }
            if name == "memory" {
                return Ok(self.memory.summary());
            }
            return self.restore(ctx, parse(p)?).await;
        }
        if name == "dj_audio" {
            if !matches!(&req.origin, Origin::Engine { engine: id } | Origin::Addon { id } if id.as_str() == "dj")
                && !matches!(&req.origin, Origin::Engine {engine} if engine.as_str() == "dj.ai" && p.get("prefetch_ids").is_some())
            {
                return Err(ApiError::new(ErrorCode::Denied, "Only DJ can load a deck."));
            }
            if let Some(value) = p.get("prefetch_ids") {
                let ids: Vec<String> = parse(value.clone())?;
                let offline: Vec<String> =
                    parse(p.get("offline_ids").cloned().unwrap_or(json!([])))?;
                if ids.len() > 10
                    || offline.len() > 10
                    || ids.iter().any(|id| id.is_empty() || id.len() > 512)
                {
                    return Err(bad());
                }
                if ids.is_empty() {
                    self.decks = Default::default();
                    self.deck_scope = None;
                    return Ok(json!({"ready":0}));
                }
                let scope = p["scope"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(bad)?;
                if !matches!(ctx.ask("server", "dj_scope", json!({})).await, Outcome::Ok(v) if v == scope)
                {
                    self.decks = Default::default();
                    self.deck_scope = None;
                    return Err(ApiError::new(ErrorCode::Denied, "Refresh the DJ profile."));
                }
                if self.deck_scope.as_deref() != Some(scope) {
                    self.decks = Default::default();
                    self.deck_scope = Some(scope.to_owned());
                }
                return Ok(json!({"ready":self.decks.decks(ctx, &ids, &offline)}));
            }
            let cache = if self.deck_scope.is_some() {
                self.decks.shared()
            } else {
                self.mixer.lock().unwrap().rolling.shared()
            };
            return paired::dj_audio(ctx, cache, p).await;
        }
        if name == "download_chunk" {
            if !matches!(&req.origin, Origin::Engine{engine} if engine.as_str()=="library") {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Only Library can download songs.",
                ));
            }
            return match ctx.ask("server", "stream_read", p).await {
                Outcome::Ok(v) => Ok(v),
                Outcome::Error(e) => Err(e),
            };
        }
        if name == "set_skip_segments" {
            if !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="podcasts") {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Only Podcasts may mark ads.",
                ));
            }
            let SkipSegments { episode, segments } = parse(p)?;
            let mut m = self.mixer.lock().unwrap();
            if m.episode.as_ref().is_some_and(|e| {
                e.book.is_none() && episode.as_ref().is_none_or(|id| *id == e.request.episode)
            }) {
                m.ads.install(segments)
            }
            return Ok(Value::Null);
        }
        if name == "sleep" {
            let mut m = self.mixer.lock().unwrap();
            m.sleep = if p["off"] == true {
                None
            } else if p["at"] == "chapter_end" {
                let book = m.book().ok_or_else(bad)?;
                Some(Sleep::Chapter(
                    (book.chapter_end(m.position().seconds) * RATE as f64).round() as usize,
                ))
            } else {
                let minutes = p["minutes"]
                    .as_u64()
                    .filter(|v| (1..=1440).contains(v))
                    .ok_or_else(bad)?;
                Some(Sleep::Time(
                    std::time::SystemTime::now() + Duration::from_secs(minutes * 60),
                ))
            };
            m.changed(ctx, false);
            return Ok(Value::Null);
        }
        if matches!(
            name,
            "seek" | "previous" | "next" | "jump" | "set_voice" | "set_speed"
        ) {
            let current = {
                let m = self.mixer.lock().unwrap();
                m.book().map(|book| (book.clone(), m.position().seconds))
            };
            if let Some((mut book, t)) = current {
                let target = if name == "set_speed" {
                    Arc::make_mut(&mut book).voice.rate = p["rate"]
                        .as_f64()
                        .filter(|n| (0.5..=3.).contains(n))
                        .ok_or_else(bad)?;
                    t
                } else if name == "set_voice" {
                    let voice = &mut Arc::make_mut(&mut book).voice;
                    voice.skip_silence = p["skip_silence"].as_bool().ok_or_else(bad)?;
                    voice.boost = p["boost"].as_bool().ok_or_else(bad)?;
                    t
                } else if name == "jump" {
                    let n = p["seconds"]
                        .as_i64()
                        .filter(|n| matches!(*n, -30 | -15 | 15 | 30))
                        .ok_or_else(bad)?;
                    (t + n as f64).clamp(0., (book.duration - 1. / RATE as f64).max(0.))
                } else if name == "seek" {
                    parse::<Seconds>(p)?.seconds
                } else {
                    book.target(t, name == "next")?
                };
                let stream = episode::Stream::open_book(ctx, book, target).await?;
                let mut m = self.mixer.lock().unwrap();
                m.rewind((target * RATE as f64).round() as usize);
                m.episode = Some(stream);
                if matches!(m.sleep, Some(Sleep::Chapter(_))) {
                    m.sleep = m.book().map(|b| {
                        Sleep::Chapter((b.chapter_end(target) * RATE as f64).round() as usize)
                    });
                }
                if matches!(name, "previous" | "next") {
                    m.status = Status::Playing;
                }
                m.changed(ctx, false);
                ctx.announce("player.position", m.position());
                return Ok(Value::Null);
            }
        }
        if matches!(
            name,
            "play_file" | "preview" | "preview_control" | "preview_stop"
        ) {
            return self.outside(ctx, name, p).await;
        }
        if matches!(
            name,
            "play" | "play_episode" | "set_queue" | "next" | "previous"
        ) {
            self.mixer.lock().unwrap().stop_preview(ctx, false);
        }
        let from_list =
            matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="playlists");
        if matches!(name, "set_shuffle" | "set_repeat") {
            let (list, smart, mut settings) = {
                let m = self.mixer.lock().unwrap();
                (m.list.clone(), m.smart, m.settings.clone())
            };
            if matches!(req.origin, Origin::Engine { .. }) {
                if !from_list {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "Only Playlists may apply list options.",
                    ));
                }
                if list.is_none() || list.as_deref() != p["id"].as_str() {
                    return Ok(Value::Null);
                }
            }
            let mut update = json!({"id":list});
            if name == "set_shuffle" {
                settings.shuffle = parse::<SetShuffle>(p)?.on;
                update["shuffle"] = json!(settings.shuffle);
            } else {
                settings.repeat = parse::<SetRepeat>(p)?.mode;
                if smart && settings.repeat == Repeat::All {
                    return Err(bad());
                }
                update["repeat"] = json!(settings.repeat);
            }
            if list.is_some()
                && !from_list
                && let Outcome::Error(e) = ctx.ask("playlists", "set_options", update).await
            {
                return Err(e);
            }
            ctx.settings().set(json!(settings))?;
            let mut m = self.mixer.lock().unwrap();
            m.settings = settings;
            if name == "set_shuffle" {
                ctx.announce("player.state", m.report());
            } else {
                m.next = None;
                m.changed(ctx, false);
            }
            return Ok(Value::Null);
        }
        if name == "set_queue" {
            let SetQueue {
                mut ids,
                mut start,
                source,
            } = parse(p.clone())?;
            if start >= ids.len().max(1) || ids.iter().any(String::is_empty) {
                return Err(bad());
            }
            if !ids.is_empty() && source.as_deref() != Some("single") {
                let lookup = ctx.ask("library", "skipped", json!({"ids":ids}));
                let result = if ids.iter().all(|id| id.starts_with("server:")) {
                    // Skip preferences are optional. The host authorizes each stream.
                    match tokio::time::timeout(Duration::from_millis(150), lookup).await {
                        Err(_) => Outcome::Ok(json!([])),
                        Ok(Outcome::Error(e))
                            if matches!(e.code, ErrorCode::Timeout | ErrorCode::Busy) =>
                        {
                            Outcome::Ok(json!([]))
                        }
                        Ok(reply) => reply,
                    }
                } else {
                    lookup.await
                };
                let skip: std::collections::HashSet<String> = match result {
                    Outcome::Ok(value) => parse(value)?,
                    Outcome::Error(e) => return Err(e),
                };
                start = ids[..start].iter().filter(|id| !skip.contains(*id)).count();
                ids.retain(|id| !skip.contains(id));
                if start >= ids.len() {
                    start = 0
                }
            }
            let whole = start == 0 && (from_list || source.as_deref() == Some("all"));
            let list = if from_list && let Some(id) = p["list_id"].as_str() {
                let mut settings = self.mixer.lock().unwrap().settings.clone();
                settings.shuffle = p["shuffle"].as_bool().ok_or_else(bad)?;
                settings.repeat = parse(p["repeat"].clone())?;
                let smart = p["smart"] == true;
                if smart && settings.repeat == Repeat::All {
                    return Err(bad());
                }
                if start != 0 || ids.is_empty() {
                    return Err(bad());
                }
                ctx.settings().set(json!(settings))?;
                Some((Some(id.to_owned()), settings))
            } else if whole
                && (from_list || matches!(req.origin, Origin::LocalUi))
                && p.get("shuffle").is_some()
            {
                let mut settings = self.mixer.lock().unwrap().settings.clone();
                settings.shuffle = p["shuffle"].as_bool().ok_or_else(bad)?;
                ctx.settings().set(json!(settings))?;
                Some((None, settings))
            } else {
                None
            };
            self.remember(None);
            let mut m = self.mixer.lock().unwrap();
            m.reset();
            m.ids = ids;
            m.index = start;
            // Shared stations loop without attaching a writable local playlist ID.
            m.smart = from_list && p["smart"] == true;
            m.list = None;
            if let Some((id, settings)) = list {
                m.list = id;
                m.settings = settings;
            }
            m.shuffle_on_load(whole, &mut rand::thread_rng());
            if whole && let Some(skips) = p["mood_skips"].as_array().filter(|v| !v.is_empty()) {
                let skipped: std::collections::HashSet<_> =
                    skips.iter().take(128).filter_map(Value::as_str).collect();
                m.ids.sort_by_key(|id| skipped.contains(id.as_str()));
            }
            m.changed(ctx, true);
            return Ok(Value::Null);
        }
        match name {
            "set_stem" => return self.set_stem(ctx, parse::<SetStem>(p)?.part),
            "play_episode" | "play" if name == "play_episode" || p.get("book").is_some() => {
                let stream = if name == "play_episode" {
                    if !matches!(req.origin, Origin::Engine { engine } if engine.as_str() == "podcasts")
                    {
                        return Err(ApiError::new(
                            ErrorCode::Denied,
                            "Only Podcasts may start an episode.",
                        ));
                    }
                    episode::Stream::open(ctx, parse(p)?).await?
                } else {
                    let book = book::Book::checked(p["book"].clone(), &req.origin)?;
                    let seconds = book.seconds;
                    episode::Stream::open_book(ctx, book, seconds).await?
                };
                if self
                    .output
                    .as_ref()
                    .is_none_or(|d| d.lock().unwrap().failed())
                {
                    let device = self.mixer.lock().unwrap().settings.device_id.clone();
                    self.open(&device)?;
                }
                self.remember(None);
                {
                    let mut m = self.mixer.lock().unwrap();
                    m.reset();
                    m.ids.clear();
                    m.index = 0;
                    m.list = None;
                    m.smart = false;
                    m.frame = (stream.request.seconds * RATE as f64).round() as usize;
                    m.episode = Some(stream);
                    m.status = Status::Playing;
                    m.changed(ctx, true);
                }
                self.watch(ctx.clone());
                return Ok(Value::Null);
            }
            "seek" | "set_speed" => {
                let episode = {
                    let m = self.mixer.lock().unwrap();
                    m.episode
                        .as_ref()
                        .map(|s| (s.request.clone(), s.rate, m.position().seconds))
                };
                if let Some((mut request, mut rate, position)) = episode {
                    let seconds = if name == "set_speed" {
                        rate = p["rate"]
                            .as_f64()
                            .filter(|v| (0.5..=3.).contains(v))
                            .ok_or_else(bad)?;
                        position
                    } else {
                        parse::<Seconds>(p)?.seconds
                    };
                    request.seconds = seconds;
                    let stream = if request.episode.starts_with("server:") {
                        if name == "set_speed" {
                            return Err(bad());
                        }
                        let cache = self.mixer.lock().unwrap().rolling.focus(&request.episode);
                        episode::Stream::open_cached(ctx, request.episode, seconds, cache).await?
                    } else {
                        episode::Stream::open_at_rate(ctx, request, rate).await?
                    };
                    let mut m = self.mixer.lock().unwrap();
                    m.ads.seek(seconds);
                    m.rewind((seconds * RATE as f64).round() as usize);
                    m.episode = Some(stream);
                    ctx.announce("player.position", m.position());
                    return Ok(Value::Null);
                }
            }
            "advance_stream" if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="player") =>
            {
                let Some((index, deadline)) = self.mixer.lock().unwrap().pending_advance(&p) else {
                    return Ok(Value::Null);
                };
                // A core request timeout only drops the reply, so bound the decoder open too.
                return tokio::time::timeout_at(
                    deadline,
                    self.play(
                        ctx,
                        Play {
                            song: None,
                            queue_index: Some(index),
                        },
                        false,
                        0.,
                        name == "previous",
                    ),
                )
                .await
                .map_err(|_| failed())?;
            }
            "play" => {
                let seconds = match p.get("seconds") {
                    Some(t) if matches!(req.origin, Origin::LocalUi) => {
                        t.as_f64().filter(|v| *v >= 0.).ok_or_else(bad)?
                    }
                    _ => 0.,
                };
                return self
                    .play(
                        ctx,
                        parse(p)?,
                        matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="remote"),
                        seconds,
                        false,
                    )
                    .await;
            }
            "next" | "previous" => {
                let index = {
                    let m = self.mixer.lock().unwrap();
                    let wraps = m.settings.repeat == Repeat::All || m.smart;
                    if name == "next" {
                        if wraps && m.index + 1 == m.ids.len() {
                            0
                        } else {
                            m.index + 1
                        }
                    } else if wraps && m.index == 0 {
                        m.ids.len().checked_sub(1).ok_or_else(bad)?
                    } else {
                        m.index.checked_sub(1).ok_or_else(bad)?
                    }
                };
                return self
                    .play(
                        ctx,
                        Play {
                            song: None,
                            queue_index: Some(index),
                        },
                        false,
                        0.,
                        name == "previous",
                    )
                    .await;
            }
            "refresh_outputs" => {
                output::invalidate();
                return Ok(Value::Null);
            }
            "outputs_named" => {
                return Ok(json!(
                    output::scan()
                        .named
                        .into_iter()
                        .map(|(id, name)| json!({"id":id,"name":name}))
                        .collect::<Vec<_>>()
                ));
            }
            "outputs" => return Ok(json!(output::devices())),
            "set_volume" | "set_output" | "set_loudness" | "set_crossfade" => {
                let mut s = self.mixer.lock().unwrap().settings.clone();
                match name {
                    "set_volume" => s.volume = parse::<Volume>(p)?.volume,
                    "set_crossfade" => s.crossfade = parse::<Seconds>(p)?.seconds,
                    "set_loudness" => {
                        let v: Loudness = parse(p)?;
                        s.on = v.on;
                        s.target_lufs = v.target_lufs;
                    }
                    _ => {
                        s.device_id = parse::<OutputDevice>(p)?.device_id;
                        self.open(&s.device_id)?;
                        self.watch(ctx.clone());
                    }
                }
                if !s.valid() {
                    return Err(bad());
                }
                ctx.settings().set(json!(s))?;
                self.mixer.lock().unwrap().settings = s;
                return Ok(Value::Null);
            }
            _ => {}
        }
        // A stale transfer or rename must never pause/stop a different song.
        // Check before remember() and preview changes, then hold playback paused.
        if matches!(name, "pause" | "stop")
            && matches!(req.origin, Origin::LocalUi)
            && let Some(expected) = p.get("song")
        {
            let expected = expected.as_str().ok_or_else(bad)?;
            let mut m = self.mixer.lock().unwrap();
            if (name == "pause" && m.status != Status::Playing)
                || m.state().song.as_deref() != Some(expected)
            {
                return Ok(Value::Bool(false));
            }
            if m.status == Status::Playing {
                m.status = Status::Paused;
            }
        }
        if name == "stop" {
            self.mixer.lock().unwrap().stop_preview(ctx, false);
        }
        if matches!(name, "pause" | "stop") {
            self.remember(None);
        }
        let mut m = self.mixer.lock().unwrap();
        let mut queue = false;
        match name {
            "state" => return Ok(m.report()),
            "position" => return Ok(json!(m.position())),
            "queue" => return Ok(json!(m.queue())),
            "settings" if matches!(req.origin, Origin::Addon { .. }) => {
                return Ok(json!({"volume":m.settings.volume}));
            }
            "settings" => return Ok(json!(m.settings)),
            "pause" => {
                if m.status == Status::Playing {
                    m.status = Status::Paused
                } else if let Some((_, next)) = m.stream_boundary() {
                    // A queued advance must not reopen audio after an explicit pause.
                    // Keep the successor selected so Play starts it at frame zero.
                    m.reset();
                    m.index = next;
                    m.status = Status::Paused;
                }
            }
            "stop" => m.reset(),
            "seek" => {
                let seconds = parse::<Seconds>(p)?.seconds;
                if m.current.is_none() || !(0.0..=m.position().duration).contains(&seconds) {
                    return Err(bad());
                }
                m.rewind((seconds * RATE as f64).round() as usize);
                ctx.announce("player.position", m.position())
            }
            "enqueue" => {
                let Enqueue { ids, position } = parse(p)?;
                if ids.iter().any(String::is_empty) {
                    return Err(bad());
                }
                let at = match position {
                    Placement::Next => (m.index + 1).min(m.ids.len()),
                    Placement::End => m.ids.len(),
                };
                m.ids.splice(at..at, ids);
                queue = true
            }
            "remove" => {
                let i = parse::<Remove>(p)?.queue_index;
                if i >= m.ids.len() {
                    return Err(bad());
                }
                m.ids.remove(i);
                if i == m.index {
                    m.reset();
                    m.index = i.min(m.ids.len().saturating_sub(1))
                } else if i < m.index {
                    m.index -= 1
                }
                queue = true
            }
            "move" => {
                let Move { from, to } = parse(p)?;
                if from >= m.ids.len() || to >= m.ids.len() {
                    return Err(bad());
                }
                let id = m.ids.remove(from);
                m.ids.insert(to, id);
                if from == m.index {
                    m.index = to
                } else if from < m.index && to >= m.index {
                    m.index -= 1
                } else if from > m.index && to <= m.index {
                    m.index += 1
                }
                queue = true
            }
            _ => {
                return Err(ApiError::new(
                    ErrorCode::NotImplemented,
                    "Unknown player method.",
                ));
            }
        }
        if queue {
            m.next = None
        }
        m.changed(ctx, queue);
        Ok(Value::Null)
    }
}
impl Settings {
    fn valid(&self) -> bool {
        (0.0..=1.).contains(&self.volume)
            && (self.crossfade == 0. || (0.5..=30.).contains(&self.crossfade))
            && (-24.0..=-9.).contains(&self.target_lufs)
    }
}
fn expose_to_addons(spec: &mut MethodSpec) {
    let mut params = json!({"type":"object","additionalProperties":false});
    let mut params_example = json!({});
    let mut reply = json!({"type":"null"});
    let mut reply_example = Value::Null;
    let permission = match spec.name.as_str() {
        "play" => {
            params["properties"] =
                json!({"song":{"type":"string"},"queue_index":{"type":"integer","minimum":0}});
            params["not"] = json!({"required":["song","queue_index"]});
            params_example = json!({"song":"example"});
            "player.control"
        }
        "pause" | "stop" | "next" | "previous" => "player.control",
        "settings" => {
            reply = json!({"type":"object","required":["volume"],"properties":{"volume":{"type":"number","minimum":0,"maximum":1}}});
            reply_example = json!({"volume":0.5});
            "player.read"
        }
        "set_volume" => {
            params["properties"] = json!({"volume":{"type":"number","minimum":0,"maximum":1}});
            params["required"] = json!(["volume"]);
            params_example = json!({"volume":0.5});
            "player.control"
        }
        "enqueue" => {
            params["properties"] = json!({"ids":{"type":"array","items":{"type":"string","minLength":1}},"position":{"enum":["next","end"]}});
            params["required"] = json!(["ids", "position"]);
            params_example = json!({"ids":["example"],"position":"next"});
            "player.control"
        }
        "seek" => {
            params["properties"] = json!({"seconds":{"type":"number","minimum":0}});
            params["required"] = json!(["seconds"]);
            params_example = json!({"seconds":10});
            "player.control"
        }
        "set_queue" => {
            params["properties"] = json!({"ids":{"type":"array","items":{"type":"string","minLength":1}},"start":{"type":"integer","minimum":0}});
            params["required"] = json!(["ids", "start"]);
            params_example = json!({"ids":["example"],"start":0});
            "player.control"
        }
        "state" => {
            reply = json!({"type":"object","required":["state","part","song","queue_index"],"properties":{"state":{"enum":["playing","paused","stopped"]},"part":{"enum":["original","vocals","instrumental"]},"song":{"type":["string","null"]},"queue_index":{"type":["integer","null"]}}});
            reply_example =
                json!({"state":"stopped","part":"original","song":null,"queue_index":null});
            "player.read"
        }
        "queue" => {
            reply = json!({"type":"object","required":["ids","start"],"properties":{"ids":{"type":"array","items":{"type":"string"}},"start":{"type":["integer","null"]}}});
            reply_example = json!({"ids":[],"start":null});
            "player.read"
        }
        "position" => {
            reply = json!({"type":"object","required":["seconds","duration"],"properties":{"seconds":{"type":"number"},"duration":{"type":"number"}}});
            reply_example = json!({"seconds":0,"duration":0});
            "player.read"
        }
        _ => return,
    };
    spec.allowed.push(OriginKind::Addon);
    spec.permission = Some(permission.into());
    spec.addon_doc = Some(AddonDoc {
        params,
        reply,
        params_example,
        reply_example,
    });
}

#[async_trait::async_trait]
impl Engine for Player {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "player".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                "play",
                "play_episode",
                "set_skip_segments",
                "cache_folder",
                "set_stream_quality",
                "memory",
                "restore",
                "network_changed",
                "advance_stream",
                "download_chunk",
                "dj_audio",
                "jump",
                "sleep",
                "set_voice",
                "set_speed",
                "preview",
                "preview_control",
                "preview_stop",
                "play_file",
                "set_stem",
                "pause",
                "stop",
                "seek",
                "next",
                "previous",
                "queue",
                "set_queue",
                "set_shuffle",
                "set_repeat",
                "enqueue",
                "remove",
                "move",
                "set_volume",
                "set_output",
                "outputs_named",
                "cast_tap",
                "refresh_outputs",
                "outputs",
                "set_crossfade",
                "set_loudness",
                "state",
                "position",
                "settings",
            ]
            .into_iter()
            .map(|name| {
                let mut spec = MethodSpec::local(name);
                if name == "dj_audio" {
                    spec.timeout_ms = 15000;
                    spec.allowed = vec![OriginKind::Engine, OriginKind::Addon];
                    spec.permission = Some("library.read".into());
                    spec.addon_doc = Some(AddonDoc {
                        params: json!({"type":"object","required":["song","offset"]}),
                        reply: json!({"type":"object","required":["offset","data","length","variant","scope"]}),
                        params_example: json!({"song":"server:source:id","offset":0}),
                        reply_example: json!({"offset":0,"data":"AA==","length":1,"variant":"opus-example","scope":"example"}),
                    });
                }
                if name == "cast_tap" {
                    spec.allowed = vec![OriginKind::Engine];
                }
                if matches!(name, "play" | "seek" | "pause" | "next") {
                    spec.allowed.push(OriginKind::Companion)
                }
                if matches!(
                    name,
                    "play_episode" | "set_skip_segments" | "advance_stream" | "download_chunk"
                ) {
                    spec.allowed = vec![OriginKind::Engine];
                    spec.timeout_ms = 60000;
                }
                if matches!(
                    name,
                    "play" | "next" | "previous" | "play_file" | "preview" | "restore"
                ) {
                    spec.timeout_ms = 60000
                }
                if Self::remote_only(name)
                    || matches!(
                        name,
                        "play" | "set_queue" | "enqueue" | "set_shuffle" | "set_repeat"
                    )
                {
                    spec.allowed.push(OriginKind::Engine)
                }
                expose_to_addons(&mut spec);
                spec
            })
            .collect(),
            topics: vec![
                "player.memory_error".into(),
                "player.output_changed".into(),
                "player.preview".into(),
                "player.state".into(),
                "player.position".into(),
                "player.queue".into(),
                "player.skipped".into(),
            ],
            module: Some("music".parse().unwrap()),
            topic_permissions: ["player.state", "player.position", "player.queue"]
                .map(|s| (s.to_owned(), "player.read".into()))
                .into(),
            depends_on: vec!["library".parse().unwrap()],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        let settings: Settings = parse(ctx.settings().get())?;
        if !settings.valid() {
            return Err(bad());
        }
        self.mixer.lock().unwrap().settings = settings;
        self.memory = memory::Memory::load(ctx);
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match self.run(req, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.decks = Default::default();
        self.deck_scope = None;
        if let Some(t) = self.tick.take() {
            t.abort()
        }
        self.output = None;
        self.remember(None);
        let mut mixer = self.mixer.lock().unwrap();
        mixer.tap = None;
        mixer.rolling = paired::Rolling::default();
        mixer.reset()
    }
}
#[cfg(test)]
mod tests;
