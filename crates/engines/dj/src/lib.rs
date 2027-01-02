pub mod dj_match;
mod mixer;
mod paired;
use amp_output as output;
mod outside;
pub mod wire;

use amp_engine_sdk::*;
use mixer::{Audio, Mixer, RATE, Voice};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use wire::*;

fn notify(tx: &watch::Sender<bool>, current: bool) -> bool {
    tx.send_if_modified(|previous| std::mem::replace(previous, current) != current)
}

fn bad() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Check the deck, song and mixer parameters.",
    )
}
fn denied() -> ApiError {
    ApiError::new(
        ErrorCode::Denied,
        "This control is unavailable in the current DJ mode.",
    )
}
fn failed() -> ApiError {
    ApiError::new(
        ErrorCode::Failed,
        "The audio source or output is unavailable.",
    )
}
fn parse<T: DeserializeOwned>(v: Value) -> Result<T, ApiError> {
    serde_json::from_value(v).map_err(|_| bad())
}
enum LoadMode {
    Full,
    Stems,
    Deck,
    Mix,
}
async fn load(ctx: &Ctx, song: String) -> Result<Audio, ApiError> {
    load_song(ctx, song, LoadMode::Full).await
}
async fn load_song(ctx: &Ctx, song: String, mode: LoadMode) -> Result<Audio, ApiError> {
    if song.is_empty() {
        return Err(bad());
    }
    let data = match ctx.ask("library", "song", json!({"id":song})).await {
        Outcome::Ok(data) => data,
        Outcome::Error(e) => return Err(e),
    };
    let path = data["path"].as_str().ok_or_else(failed)?.to_owned();
    // Android DJ has its own UID. Only the host can open Library files and offline copies.
    let local = !path.is_empty();
    let stream = if matches!(mode, LoadMode::Deck | LoadMode::Mix)
        && !local
        && song.starts_with("server:")
    {
        Some(paired::open(ctx, &song).await?)
    } else {
        None
    };
    let samples = if stream.is_some() {
        Vec::new()
    } else if cfg!(target_os = "android") || (!local && song.starts_with("server:")) {
        paired::decode(ctx, &song, local).await?
    } else {
        tokio::task::spawn_blocking(move || amp_pcm::decode(std::path::Path::new(&path)))
            .await
            .map_err(|_| failed())?
            .map_err(|_| failed())?
    };
    if stream.is_none() && samples.len() < 2 {
        return Err(failed());
    }
    let full = matches!(mode, LoadMode::Stems);
    let optional = matches!(mode, LoadMode::Mix)
        && local
        && !cfg!(target_os = "android")
        && data["lab_stems"]["vocals"].is_string();
    let parts = if full || optional {
        let paths = data["lab_stems"].clone();
        let expected = samples.len();
        let decoded = tokio::task::spawn_blocking(move || {
            let read = |part: &str| {
                let path = paths[part].as_str().ok_or_else(|| {
                    ApiError::new(ErrorCode::NotFound, "Prepare this song in Lab first.")
                })?;
                let track = amp_pcm::decode(std::path::Path::new(path)).map_err(|_| failed())?;
                if track.len() != expected {
                    return Err(bad());
                }
                Ok(Some(Arc::new(track)))
            };
            Ok::<_, ApiError>(mixer::Parts {
                vocals: read("vocals")?,
                drums: if full { read("drums")? } else { None },
                bass: if full { read("bass")? } else { None },
                three: full,
                gains: [1.; 4],
            })
        })
        .await
        .map_err(|_| failed())
        .and_then(|result| result);
        if full { Some(decoded?) } else { decoded.ok() }
    } else {
        None
    };
    let prep = &data["preparation"];
    let mut cues = vec![(0, prep["cue_in"].as_f64().unwrap_or(0.))];
    if let Some(rows) = data["cues"].as_array() {
        for row in rows {
            if let (Some(index), Some(seconds)) = (
                row["number"].as_u64().and_then(|v| u16::try_from(v).ok()),
                row["seconds"].as_f64(),
            ) {
                cues.push((index, seconds));
            }
        }
    }
    for pad in data["dj_pads"].as_array().into_iter().flatten() {
        if let (Some(n @ 0..=7), Some(at)) = (pad[0].as_u64(), pad[1].as_f64()) {
            if n == 0 {
                cues[0].1 = at;
            } else if !cues.iter().any(|c| c.0 == n as u16) {
                cues.push((n as u16, at));
            }
        }
    }
    Ok(Audio {
        stream,
        parts,
        song,
        samples: Arc::new(samples),
        key: prep["key"].as_str().map(str::to_owned),
        bpm: prep["bpm"].as_f64(),
        cues,
    })
}
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
struct CueBus {
    shared: AtomicBool,
    level: AtomicU32,
}
impl Default for CueBus {
    fn default() -> Self {
        Self {
            shared: AtomicBool::new(false),
            level: AtomicU32::new(0.5f32.to_bits()),
        }
    }
}
impl CueBus {
    fn render(&self, voice: &mut Voice, out: &mut [f32], shared: bool) {
        let gain = f32::from_bits(self.level.load(Ordering::Relaxed));
        let mut temp = [0.; 480];
        for chunk in out.chunks_mut(temp.len()) {
            let samples = &mut temp[..chunk.len()];
            mixer::preview_block(voice, samples);
            for (sample, cue) in chunk.iter_mut().zip(samples) {
                *sample = ((if shared { *sample } else { 0. }) + *cue * gain).clamp(-1., 1.);
            }
        }
    }
}

#[derive(Default)]
pub struct Dj {
    bus: Arc<CueBus>,
    mix_pin: Option<String>,
    phone_pin: Option<String>,
    monitor: Option<tokio::task::JoinHandle<()>>,
    filters: Option<(&'static str, amp_filter_api::Factory)>,
    mixer: Arc<Mutex<Mixer>>,
    preview: Arc<Mutex<Voice>>,
    main: Option<output::Output>,
    headphones: Option<output::Output>,
    main_id: Option<String>,
    preview_id: Option<String>,
    tick: Option<tokio::task::JoinHandle<()>>,
    live: Option<watch::Sender<bool>>,
}
impl Drop for Dj {
    fn drop(&mut self) {
        if let Some(task) = self.monitor.take() {
            task.abort()
        }
        if let Some(tick) = self.tick.take() {
            tick.abort();
        }
    }
}
impl Dj {
    pub fn with_filters(provider: &'static str, factory: amp_filter_api::Factory) -> Self {
        let mut dj = Self::default();
        dj.filters = Some((provider, factory));
        dj
    }

    fn stream(&mut self, id: String, preview: bool) -> Result<(), ApiError> {
        let conflict = || {
            ApiError::new(
                ErrorCode::Failed,
                if cfg!(target_os = "android") {
                    "This phone can't play to two places at once with that pair. Try a USB audio adapter, or wired headphones."
                } else {
                    "Select separate outputs or channel pairs for the mix and headphones."
                },
            )
        };
        let bus = self.bus.clone();
        let active = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ready = active.clone();
        let voice = self.preview.clone();
        let mixer = self.mixer.clone();
        let out = output::open(&id, move |buf| {
            if ready.load(std::sync::atomic::Ordering::Acquire) {
                if preview {
                    if let Ok(mut v) = voice.try_lock() {
                        return bus.render(&mut v, buf, false);
                    }
                } else if let Ok(mut m) = mixer.try_lock() {
                    m.render(buf);
                    if bus.shared.load(Ordering::Acquire)
                        && let Ok(mut v) = voice.try_lock()
                    {
                        bus.render(&mut v, buf, true);
                    }
                    return;
                }
            }
            buf.fill(0.);
        })
        .map_err(|_| if preview { conflict() } else { failed() })?;
        if preview {
            if self
                .main
                .as_ref()
                .is_some_and(|o| output::conflicts(o, &out))
            {
                return Err(conflict());
            }
            self.bus.shared.store(false, Ordering::Release);
            self.headphones = Some(out);
            self.preview_id = Some(id);
        } else {
            if self
                .headphones
                .as_ref()
                .is_some_and(|o| output::conflicts(o, &out))
            {
                self.headphones = None;
                self.preview_id = None;
            }
            self.main = Some(out);
            self.main_id = Some(id);
        }
        active.store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    fn open(&mut self, id: String, preview: bool) -> Result<(), ApiError> {
        if preview && self.main.is_none() && id != "null" {
            self.open("default".into(), false)?;
        }
        if id == "null" {
            self.stream(id.clone(), preview)?;
        } else {
            let devices = output::scan();
            let selected = devices.route(&id).to_owned();
            if preview && selected == "default" {
                self.auto_phones(&devices);
            } else {
                self.stream(selected, preview)?;
            }
        }
        if preview {
            self.phone_pin = Some(id)
        } else {
            self.mix_pin = Some(id.clone());
            if id != "null" {
                self.follow_phones(&output::scan());
            }
        }
        Ok(())
    }
    fn follow_phones(&mut self, devices: &output::Devices) {
        let requested = devices.route(self.phone_pin.as_deref().unwrap_or("default"));
        if requested != "default" {
            if self.preview_id.as_deref() == Some(requested)
                && self.headphones.as_ref().is_some_and(|o| !o.failed())
            {
                return;
            }
            if self.stream(requested.to_owned(), true).is_ok() {
                return;
            }
        }
        self.auto_phones(devices)
    }
    fn auto_phones(&mut self, devices: &output::Devices) {
        for id in &devices.headphones {
            if self.stream(id.clone(), true).is_ok() {
                return;
            }
        }
        self.headphones = None;
        self.preview_id = Some("default".into());
        // A disconnected headphone route must never spill a private cue into the room.
        *self.preview.lock().unwrap() = Voice::default();
        self.bus.shared.store(true, Ordering::Release);
    }
    fn refresh_outputs(&mut self, ctx: &Ctx) -> Result<Value, ApiError> {
        let devices = output::scan();
        let old_mix = self.main_id.clone();
        let old_phones = self.preview_id.clone();
        if let Some(from) = old_mix.as_deref() {
            let target = devices.route(self.mix_pin.as_deref().unwrap_or("default"));
            if target == "default"
                || target != from
                || self.main.as_ref().is_some_and(output::Output::failed)
            {
                self.stream(target.into(), false)?;
            }
            self.follow_phones(&devices);
        }
        for (which, from, to) in [
            ("mix", old_mix, &self.main_id),
            ("headphones", old_phones, &self.preview_id),
        ] {
            if let (Some(from), Some(to)) = (from, to)
                && from != *to
            {
                ctx.announce("dj.output_changed",json!({"which":which,"from":from,"to":to,"reason":output::Devices::reason(&from,to)}));
            }
        }
        ctx.announce(
            "dj.outputs_changed",
            json!({"outputs":devices.ids(),"main":self.main_id,"preview":self.preview_id}),
        );
        Ok(Value::Null)
    }

    fn watch_routes(&mut self, ctx: &Ctx) {
        if cfg!(target_os = "android")
            || self.monitor.is_some()
            || self.main_id.as_deref() == Some("null")
        {
            return;
        }
        let Some(monitor) = output::Monitor::start() else {
            return;
        };
        let route = ctx.clone();
        self.monitor = Some(tokio::spawn(async move {
            let mut first = true;
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                if monitor.changed().is_some() {
                    if !first {
                        route.ask("dj", "refresh_outputs", json!({})).await;
                    }
                    first = false;
                }
            }
        }));
    }
    fn remote_action(name: &str) -> bool {
        matches!(
            name,
            "state"
                | "load"
                | "play"
                | "pause"
                | "cue"
                | "sync"
                | "set_tempo"
                | "set_fader"
                | "set_crossfader"
                | "set_eq"
                | "set_filter"
        )
    }
    async fn run(&mut self, req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
        let local_ui = matches!(&req.origin, Origin::LocalUi);
        let ai = match req.origin {
            Origin::Engine { engine }
                if engine.as_str() == "dj" && req.method == "refresh_outputs" =>
            {
                false
            }
            Origin::Engine { engine } if engine.as_str() == "library" && req.method == "state" => {
                false
            }
            Origin::LocalUi | Origin::Companion => false,
            Origin::Engine { engine } if engine.as_str() == "dj.ai" => true,
            Origin::Engine { engine }
                if engine.as_str() == "remote" && Self::remote_action(&req.method) =>
            {
                false
            }
            _ => return Err(denied()),
        };
        let method = req.method.as_str();
        let p = req.params;
        if ai
            && !matches!(
                method,
                "load"
                    | "play"
                    | "pause"
                    | "state"
                    | "transition"
                    | "set_auto"
                    | "cancel_transition"
            )
            || !ai && matches!(method, "set_auto" | "transition" | "cancel_transition")
        {
            return Err(denied());
        }
        if method == "filters" || (FILTERS.contains(&method) && !BASIC_FILTERS.contains(&method)) {
            let advanced = if let Some((provider, _)) = self.filters {
                match ctx.ask(provider, "filters", json!({})).await {
                    Outcome::Ok(v) => parse::<Vec<String>>(v)?,
                    Outcome::Error(e) if e.code == ErrorCode::NotInstalled => vec![],
                    Outcome::Error(e) => return Err(e),
                }
            } else {
                vec![]
            };
            let available =
                |name: &&str| BASIC_FILTERS.contains(name) || advanced.iter().any(|s| s == *name);
            if method == "filters" {
                return Ok(json!(
                    FILTERS.into_iter().filter(available).collect::<Vec<_>>()
                ));
            }
            if !available(&method) {
                return Err(ApiError::new(
                    ErrorCode::NotInstalled,
                    "This filter requires an installed provider.",
                ));
            }
        }
        // The AI retries Busy on its next tick. A paused deck is not an ended song.
        if ai && method != "set_auto" && self.mixer.lock().unwrap().media_paused.is_some() {
            return Err(ApiError::new(ErrorCode::Busy, "The mix is paused."));
        }
        if method == "state" {
            return Ok(json!(self.mixer.lock().unwrap().state()));
        }
        if ai && method != "set_auto" && self.mixer.lock().unwrap().manual {
            return Err(denied());
        }
        if matches!(
            method,
            "load"
                | "load_file"
                | "load_stems"
                | "play"
                | "pause"
                | "sample_load"
                | "sample_trigger"
                | "sample_stop"
                | "side_load"
                | "side_play"
                | "preview"
                | "stop_preview"
                | "set_auto"
        ) {
            let mut mixer = self.mixer.lock().unwrap();
            if mixer.media_paused.take().is_some() {
                mixer.cancel();
            }
        }
        match method {
            "waveform" => {
                // Issue 360 overview: up to 400 peaks (0 to 1) of the song on a deck or side deck.
                let deck = p["deck"].as_str().ok_or_else(bad)?;
                let buckets = p["buckets"].as_u64().unwrap_or(200).clamp(16, 400) as usize;
                let m = self.mixer.lock().unwrap();
                let voice = match deck {
                    "a" => &m.decks[0],
                    "b" => &m.decks[1],
                    "3" | "4" | "5" | "6" => &m.side[deck.parse::<usize>().unwrap() - 3],
                    _ => return Err(bad()),
                };
                let samples = voice.audio.clone();
                drop(m);
                let (peaks, energy) = samples.map(|a| a.overview(buckets)).unwrap_or_default();
                return Ok(if p["with_energy"] == true {
                    json!({"peaks":peaks,"energy":energy})
                } else {
                    json!(peaks)
                });
            }
            "media_transport" => {
                let action = p["action"].as_str().ok_or_else(bad)?;
                if !matches!(action, "play" | "pause" | "stop") {
                    return Err(bad());
                }
                let mut mixer = self.mixer.lock().unwrap();
                if (action == "pause" && mixer.media_paused.is_some())
                    || (action == "play" && mixer.media_paused.is_none())
                {
                    return Ok(Value::Null);
                }
                let mut preview = self.preview.lock().unwrap();
                let mut restore = mixer.media_paused.take().unwrap_or_default().into_iter();
                let Mixer {
                    decks, pads, side, ..
                } = &mut *mixer;
                let mut saved = vec![];
                for voice in decks
                    .iter_mut()
                    .chain(pads)
                    .chain(side)
                    .chain(std::iter::once(&mut *preview))
                {
                    saved.push(voice.playing);
                    voice.playing =
                        action == "play" && restore.next() == Some(true) && voice.audio.is_some();
                }
                if action == "pause" {
                    mixer.media_paused = Some(saved)
                }
                if action == "stop" {
                    for deck in &mut mixer.decks {
                        deck.stop_stream();
                    }
                    for deck in &mut mixer.side {
                        deck.stop_stream();
                    }
                    preview.stop_stream();
                    mixer.cancel()
                }
                ctx.announce("dj.decks", mixer.state());
                return Ok(Value::Null);
            }
            "refresh_outputs" => return self.refresh_outputs(ctx),
            "outputs_named" => {
                return Ok(json!(
                    output::scan()
                        .named
                        .into_iter()
                        .map(|(id, name)| json!({"id":id,"name":name}))
                        .collect::<Vec<_>>()
                ));
            }
            "set_cue_level" => {
                let level = p["value"]
                    .as_f64()
                    .filter(|v| (0.0..=1.0).contains(v))
                    .ok_or_else(bad)?;
                self.bus
                    .level
                    .store((level as f32).to_bits(), Ordering::Relaxed);
                return Ok(Value::Null);
            }
            "outputs" => return Ok(json!(output::devices())),
            "set_output" | "set_preview_output" => {
                let Device { device_id } = parse(p)?;
                self.open(device_id, method == "set_preview_output")?;
                self.watch_routes(ctx);
                return Ok(Value::Null);
            }
            "listen" => {
                // Preview is independent of automation and never uses a shared master bus.
                let i = match p.get("deck") {
                    Some(Value::Null) => {
                        *self.preview.lock().unwrap() = Voice::default();
                        return Ok(Value::Null);
                    }
                    Some(deck) if deck == "a" => 0,
                    Some(deck) if deck == "b" => 1,
                    _ => return Err(bad()),
                };
                if self.headphones.as_ref().is_none_or(output::Output::failed) {
                    self.open(
                        self.phone_pin.clone().unwrap_or_else(|| "default".into()),
                        true,
                    )?;
                    self.watch_routes(ctx);
                }
                if self.bus.shared.load(Ordering::Acquire) || self.headphones.is_none() {
                    return Err(ApiError::new(
                        ErrorCode::Failed,
                        "Select a separate headphones output before listening to a deck.",
                    ));
                }
                let m = self.mixer.lock().unwrap();
                let v = &m.decks[i];
                let mut cue = self.preview.lock().unwrap();
                cue.load(v.audio.as_ref().ok_or_else(bad)?.clone());
                cue.seek(v.pos.round());
                cue.rate = v.rate;
                cue.playing = true;
                return Ok(Value::Null);
            }
            "preview" => {
                if !self.bus.shared.load(Ordering::Acquire)
                    && self.headphones.as_ref().is_none_or(output::Output::failed)
                {
                    self.open("default".into(), true)?;
                    self.watch_routes(ctx);
                }
                let Preview { song } = parse(p)?;
                let audio = load(ctx, song).await?;
                let mut voice = self.preview.lock().unwrap();
                voice.load(audio);
                voice.playing = true;
                return Ok(Value::Null);
            }
            "stop_preview" => {
                *self.preview.lock().unwrap() = Voice::default();
                return Ok(Value::Null);
            }
            _ => {}
        }
        let audio = match method {
            "load_file" => {
                let path = std::path::PathBuf::from(p["path"].as_str().ok_or_else(bad)?);
                let (file, bpm, offset) = tokio::task::spawn_blocking(move || {
                    let file = amp_pcm::opened(&path)?;
                    let (bpm, offset) = outside::grid(&file.samples, file.bpm);
                    Ok::<_, String>((file, bpm, offset))
                })
                .await
                .map_err(|_| failed())?
                .map_err(|_| failed())?;
                Some(Audio {
                    stream: None,
                    parts: None,
                    song: file.id,
                    samples: Arc::new(file.samples),
                    key: file.key,
                    bpm,
                    cues: vec![(0, offset)],
                })
            }
            "load_stems" => {
                let spec: LoadStems = parse(p.clone())?;
                if spec.prepared.unwrap_or(false) {
                    if spec.vocals.is_some() || spec.drums.is_some() {
                        return Err(bad());
                    }
                    Some(load_song(ctx, spec.song, LoadMode::Stems).await?)
                } else {
                    let vocals = match spec.vocals {
                        Some(id) => Some(load(ctx, id).await?.samples),
                        None => None,
                    };
                    let mut source = load(ctx, spec.song).await?;
                    let drums = match spec.drums {
                        Some(id) => Some(load(ctx, id).await?.samples),
                        None => None,
                    };
                    if vocals
                        .as_ref()
                        .is_some_and(|v| v.len() != source.samples.len())
                        || drums
                            .as_ref()
                            .is_some_and(|v| v.len() != source.samples.len())
                    {
                        return Err(bad());
                    }
                    source.parts = Some(mixer::Parts {
                        vocals,
                        three: drums.is_some(),
                        drums,
                        bass: None,
                        gains: [1.; 4],
                    });
                    Some(source)
                }
            }
            "load" => {
                let mode = if ai && p["prepare_vocals"] == true {
                    LoadMode::Mix
                } else {
                    LoadMode::Deck
                };
                Some(load_song(ctx, parse::<Load>(p.clone())?.song, mode).await?)
            }
            "sample_load" => Some(load(ctx, parse::<Sample>(p.clone())?.song).await?),
            "side_load" => {
                Some(load_song(ctx, parse::<SideLoad>(p.clone())?.song, LoadMode::Deck).await?)
            }
            _ => None,
        };
        if matches!(method, "play" | "scratch" | "sample_trigger" | "side_play")
            && self.main.as_ref().is_none_or(output::Output::failed)
        {
            self.open(
                self.mix_pin.clone().unwrap_or_else(|| "default".into()),
                false,
            )?;
            self.watch_routes(ctx);
        }
        let mut m = self.mixer.lock().unwrap();
        match method {
            "set_auto" => {
                let Auto { on } = parse(p)?;
                if on || !m.manual {
                    for deck in &mut m.decks {
                        deck.pause();
                    }
                }
                m.cancel();
                m.manual = !on;
            }
            "transition" => {
                m.schedule(parse(p.clone())?, p["blend"].as_str().unwrap_or_default())?
            }
            "cancel_transition" => {
                if m.transitioning() {
                    return Err(ApiError::new(
                        ErrorCode::Busy,
                        "The transition has already begun.",
                    ));
                }
                m.cancel();
            }
            "set_stem_gains" => {
                let f: StemGains = parse(p)?;
                let gains = [
                    f.vocals,
                    f.backing,
                    f.drums.unwrap_or(1.),
                    f.bass.unwrap_or(1.),
                ];
                let parts = m.decks[f.deck as usize]
                    .audio
                    .as_mut()
                    .and_then(|a| a.parts.as_mut())
                    .ok_or_else(bad)?;
                if (parts.drums.is_some() && f.drums.is_none())
                    || parts.bass.is_some() != f.bass.is_some()
                    || !gains.iter().all(|v| (0.0..=1.).contains(v))
                {
                    return Err(bad());
                }
                parts.three = f.drums.is_some();
                parts.gains = gains;
            }
            "load_file" => {
                let i = match p["deck"].as_str() {
                    Some("A") => 0,
                    Some("B") => 1,
                    Some("empty") => m
                        .decks
                        .iter()
                        .position(|d| d.audio.is_none())
                        .or_else(|| {
                            m.decks.iter().enumerate().position(|(i, d)| {
                                !d.playing
                                    && (d.fader == 0.
                                        || (i == 0 && m.cross == 1.)
                                        || (i == 1 && m.cross == -1.))
                            })
                        })
                        .ok_or_else(|| ApiError::new(ErrorCode::Busy, "Both decks are busy"))?,
                    _ => return Err(bad()),
                };
                m.cancel();
                m.manual = true;
                m.decks[i].load(audio.ok_or_else(bad)?);
                m.deck_loop[i] = None;
                let state = m.state();
                if let Some(tx) = &self.live {
                    notify(tx, m.live());
                }
                drop(m);
                ctx.announce("dj.decks", state);
                return Ok(json!({"deck":if i==0{"A"}else{"B"}}));
            }
            "load" | "load_stems" => {
                let i = parse::<SelectDeck>(p)?.deck as usize;
                if ai && m.decks[i].playing {
                    return Err(ApiError::new(ErrorCode::Busy, "That deck is playing."));
                }
                m.cancel();
                m.decks[i].load(audio.ok_or_else(bad)?);
                m.deck_loop[i] = None;
            }
            "pause" if p["dismiss"] == true => {
                let i = parse::<SelectDeck>(p.clone())?.deck as usize;
                let song = p["song"].as_str().ok_or_else(bad)?;
                if !local_ui
                    || !m.manual
                    || m.decks[i].audio.as_ref().is_none_or(|a| a.song != song)
                {
                    return Err(denied());
                }
                m.decks[i] = Voice::default();
                m.deck_loop[i] = None;
            }
            "play" | "pause" => {
                let cue = p["cue_seconds"].as_f64();
                let i = parse::<SelectDeck>(p)?.deck as usize;
                let d = &mut m.decks[i];
                if method == "play" {
                    if d.audio
                        .as_ref()
                        .and_then(|a| a.stream.as_ref())
                        .is_some_and(|s| s.failed())
                    {
                        return Err(failed());
                    }
                    let end = d.audio.as_ref().ok_or_else(bad)?.frames();
                    if ai && let Some(at) = cue {
                        d.start_at(at);
                    } else if d.pos >= end as f64 {
                        d.seek(0.);
                    }
                }
                if method == "pause" {
                    d.pause();
                } else {
                    d.playing = true;
                }
                if ai && method == "play" && !m.decks[1 - i].playing {
                    m.cross = if i == 0 { -1. } else { 1. };
                }
                if method == "pause" {
                    m.cancel();
                }
            }
            "loop" => {
                let DeckLoop { deck, beats } = parse(p)?;
                let i = deck as usize;
                if beats == 0 {
                    m.deck_loop[i] = None;
                } else {
                    if !matches!(beats, 1 | 2 | 4 | 8 | 16) {
                        return Err(bad());
                    }
                    let d = &m.decks[i];
                    let len = d.beat_frames(f64::from(beats)).ok_or_else(bad)?;
                    let frames = d.audio.as_ref().map_or(0, mixer::Audio::frames) as f64;
                    if d.pos + len > frames {
                        return Err(bad());
                    }
                    m.deck_loop[i] = Some((d.pos, d.pos + len, beats));
                }
            }
            "scratch" => {
                let delta = p["delta"]
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(bad)?;
                let release = p["release"].as_bool().ok_or_else(bad)?;
                let Load { deck, song } = parse(p)?;
                let d = &mut m.decks[deck as usize];
                if d.audio.as_ref().is_none_or(|a| a.song != song) {
                    return Err(bad());
                }
                d.scratch(delta, release);
                return Ok(Value::Null);
            }
            "jump" => {
                let DeckJump { deck, beats } = parse(p)?;
                if beats == 0 || beats.unsigned_abs() > 64 {
                    return Err(bad());
                }
                let i = deck as usize;
                let d = &mut m.decks[i];
                let step = d.beat_frames(f64::from(beats)).ok_or_else(bad)?;
                let frames = d.audio.as_ref().map_or(0, mixer::Audio::frames) as f64;
                d.seek((d.pos + step).clamp(0., (frames - 1.).max(0.)).round());
                m.deck_loop[i] = None;
            }
            "cue" => {
                let live_pad = p["seconds"]
                    .as_f64()
                    .zip(p["song"].as_str().map(str::to_owned));
                let Cue { deck, index } = parse(p)?;
                let d = &mut m.decks[deck as usize];
                let a = d.audio.as_ref().ok_or_else(bad)?;
                let pos = match live_pad {
                    Some((at, id)) if id == a.song => at,
                    Some(_) => return Err(bad()),
                    None => a.cues.iter().find(|(n, _)| *n == index).ok_or_else(bad)?.1,
                } * RATE;
                if !(0.0..a.frames() as f64).contains(&pos) {
                    return Err(bad());
                }
                d.seek(pos.round());
                // A stopped deck can be auditioned independently. A playing deck's
                // hot cue still jumps in the live mix as it did before headphones.
                if !d.playing
                    && (self.bus.shared.load(Ordering::Acquire)
                        || self.headphones.as_ref().is_some_and(|o| !o.failed()))
                {
                    let mut cue = self.preview.lock().unwrap();
                    cue.load(d.audio.as_ref().unwrap().clone());
                    cue.seek(pos.round());
                    cue.rate = d.rate;
                    cue.playing = true;
                }
            }

            "sync" => {
                let i = parse::<SelectDeck>(p)?.deck as usize;
                let reference = &m.decks[1 - i];
                let bpm = reference
                    .audio
                    .as_ref()
                    .and_then(|a| a.bpm)
                    .ok_or_else(bad)?;
                let target = m.decks[i]
                    .audio
                    .as_ref()
                    .and_then(|a| a.bpm)
                    .ok_or_else(bad)?;
                let matched =
                    amp_dj_policy::tempo_match(bpm, reference.rate, target, 0.2).ok_or_else(bad)?;
                let offset = |a: &Audio| {
                    if a.song.starts_with("file:") {
                        a.cues.first().map_or(0., |(_, s)| s * RATE)
                    } else {
                        0.
                    }
                };
                let reference_phase =
                    ((reference.pos - offset(reference.audio.as_ref().unwrap())) / RATE * bpm
                        / 60.)
                        .rem_euclid(1.);
                let d = &mut m.decks[i];
                let pulse = RATE * 60. / (target * matched.pulse_factor);
                let start = offset(d.audio.as_ref().unwrap());
                let aligned = start
                    + (((d.pos - start) / pulse - reference_phase.fract())
                        .round()
                        .max(0.)
                        + reference_phase.fract())
                        * pulse;
                if aligned >= d.audio.as_ref().unwrap().frames() as f64 {
                    return Err(bad());
                }
                d.rate = matched.rate;
                d.seek(aligned);
            }
            "brake" => {
                let Brake { deck, duration_ms } = parse(p)?;
                m.decks[deck as usize].brake(duration_ms)?;
            }
            "set_tempo" => {
                let Tempo { deck, rate } = parse(p)?;
                if !(0.5..=2.).contains(&rate) {
                    return Err(bad());
                }
                let d = &mut m.decks[deck as usize];
                d.rate = rate;
                d.seek(d.pos);
            }
            "set_key_lock" => {
                let KeyLock { deck, on } = parse(p)?;
                let d = &mut m.decks[deck as usize];
                d.locked = on;
                d.seek(d.pos);
            }
            "set_eq" => {
                let Eq {
                    deck,
                    low,
                    mid,
                    high,
                } = parse(p)?;
                let eq = [low, mid, high];
                if !eq.iter().all(|x| (-24.0..=12.).contains(x)) {
                    return Err(bad());
                }
                m.decks[deck as usize].eq = eq;
            }
            "set_filter" => {
                let (deck, hz, high_pass) = match parse(p)? {
                    Filter::Cutoff { deck, hz } if (20.0..=20000.).contains(&hz) => {
                        (deck, hz, false)
                    }
                    Filter::Sweep { deck, filter } if (-1.0..=1.).contains(&filter) => {
                        (deck, amp_pcm::filter_hz(filter), filter > 0.)
                    }
                    _ => return Err(bad()),
                };
                m.cancel();
                let voice = &mut m.decks[deck as usize];
                voice.hz = hz;
                voice.high_pass = high_pass;
            }
            "set_echo" => {
                let fx: Echo = parse(p)?;
                m.decks[fx.deck as usize].set_echo(fx)?;
            }
            "set_auto_tune" | "set_robot" | "set_lofi" | "set_flanger" | "set_reverb" => {
                use amp_filter_api::Change;
                let deck = parse::<SelectDeck>(p.clone())?.deck;
                let d = &mut m.decks[deck as usize];
                let change = match method {
                    "set_auto_tune" => Change::Tune(
                        d.audio.as_ref().and_then(|a| a.key.as_deref()),
                        parse::<AutoTune>(p)?.strength,
                    ),
                    "set_robot" => {
                        let f: Robot = parse(p)?;
                        Change::Robot(f.hz, f.mix)
                    }
                    "set_lofi" => {
                        let f: LoFi = parse(p)?;
                        Change::LoFi(f.bits, f.hold_frames, f.mix)
                    }
                    "set_flanger" => {
                        let f: Flanger = parse(p)?;
                        Change::Flanger(f.rate_hz, f.depth_ms, f.mix)
                    }
                    _ => {
                        let f: Reverb = parse(p)?;
                        Change::Reverb(f.decay_ms, f.mix)
                    }
                };
                let (_, factory) = self.filters.ok_or_else(bad)?;
                d.effects
                    .get_or_insert_with(factory)
                    .configure(change)
                    .map_err(|_| bad())?;
            }
            "set_fader" => {
                let Fader { deck, value } = parse(p)?;
                if !(0.0..=1.).contains(&value) {
                    return Err(bad());
                }
                m.decks[deck as usize].fader = value;
            }
            "set_crossfader" => {
                let Crossfader { value } = parse(p)?;
                if !(-1.0..=1.).contains(&value) {
                    return Err(bad());
                }
                m.cross = value;
            }
            "side_load" | "side_play" | "side_pause" | "side_cue" | "side_fader" | "side_sync"
            | "side_loop" | "side_move" | "side_eject" => {
                let slot = parse::<SideSlot>(p.clone())?.slot;
                if !(3..=6).contains(&slot) {
                    return Err(bad());
                }
                let i = slot as usize - 3;
                match method {
                    "side_load" => {
                        m.side[i].load(audio.ok_or_else(bad)?);
                        m.side_loop[i] = None;
                    }
                    "side_eject" => {
                        m.side[i] = Voice::default();
                        m.side_loop[i] = None;
                    }
                    "side_play" => {
                        let d = &mut m.side[i];
                        let end = d.audio.as_ref().ok_or_else(bad)?.frames();
                        if d.pos >= end as f64 {
                            d.seek(0.);
                        }
                        d.playing = true;
                    }
                    "side_pause" => m.side[i].pause(),
                    "side_cue" => {
                        let SideCue { index, .. } = parse(p)?;
                        let d = &mut m.side[i];
                        let a = d.audio.as_ref().ok_or_else(bad)?;
                        let pos = if index == 0 {
                            a.cues.first().map_or(0., |c| c.1) * RATE
                        } else {
                            a.cues.iter().find(|(n, _)| *n == index).ok_or_else(bad)?.1 * RATE
                        };
                        if !(0.0..a.frames() as f64).contains(&pos) {
                            return Err(bad());
                        }
                        d.seek(pos.round());
                    }
                    "side_fader" => {
                        let SideFader { value, .. } = parse(p)?;
                        if !(0.0..=1.).contains(&value) {
                            return Err(bad());
                        }
                        m.side[i].fader = value;
                    }
                    "side_sync" => {
                        // Match the tempo of the main deck that's playing (A if both or neither).
                        let r = if m.decks[1].playing && !m.decks[0].playing {
                            1
                        } else {
                            0
                        };
                        let reference = &m.decks[r];
                        let bpm = reference
                            .audio
                            .as_ref()
                            .and_then(|a| a.bpm)
                            .ok_or_else(bad)?;
                        let target = m.side[i]
                            .audio
                            .as_ref()
                            .and_then(|a| a.bpm)
                            .ok_or_else(bad)?;
                        let matched = amp_dj_policy::tempo_match(bpm, reference.rate, target, 0.2)
                            .ok_or_else(bad)?;
                        m.side[i].rate = matched.rate;
                    }
                    "side_loop" => {
                        let SideLoop { beats, .. } = parse(p)?;
                        if beats == 0 {
                            m.side_loop[i] = None;
                        } else {
                            if !matches!(beats, 1 | 2 | 4 | 8 | 16) {
                                return Err(bad());
                            }
                            let d = &m.side[i];
                            let a = d.audio.as_ref().ok_or_else(bad)?;
                            let bpm = a.bpm.ok_or_else(bad)?;
                            let len = f64::from(beats) * 60. / bpm * RATE;
                            let start = d.pos;
                            if start + len > a.frames() as f64 {
                                return Err(bad());
                            }
                            m.side_loop[i] = Some((start, start + len, beats));
                        }
                    }
                    _ => {
                        // side_move: hand the song, place and tempo to deck A or B for DJ⚡Ai.
                        let SideMove { to, .. } = parse(p)?;
                        let t = to as usize;
                        if m.decks[t].playing {
                            return Err(ApiError::new(ErrorCode::Busy, "That deck is playing."));
                        }
                        m.cancel();
                        let moved = std::mem::take(&mut m.side[i]);
                        let playing = moved.playing;
                        m.decks[t].load(moved.audio.clone().ok_or_else(bad)?);
                        m.deck_loop[t] = None;
                        m.decks[t].seek(moved.pos);
                        m.decks[t].rate = moved.rate;
                        m.decks[t].playing = playing;
                        m.side_loop[i] = None;
                    }
                }
            }
            "sample_volume" => {
                let Crossfader { value } = parse(p)?;
                if !(0.0..=1.).contains(&value) {
                    return Err(bad());
                }
                m.pad_gain = value;
            }
            "sample_load" | "sample_trigger" | "sample_stop" => {
                let Pad { pad } = parse(p)?;
                let v = m.pads.get_mut(pad).ok_or_else(bad)?;
                if let Some(audio) = audio {
                    if audio.frames() > 30 * RATE as usize {
                        return Err(bad());
                    }
                    v.load(audio);
                } else if method == "sample_stop" {
                    v.playing = false;
                } else {
                    if v.audio.is_none() {
                        return Err(bad());
                    }
                    v.seek(0.);
                    v.playing = true;
                }
            }
            _ => {
                return Err(ApiError::new(
                    ErrorCode::NotImplemented,
                    "Unknown DJ control.",
                ));
            }
        }
        // Decks 3–6 are yours alongside DJ⚡Ai: using them, or moving one into A or B, doesn't take over.
        if !ai && !method.starts_with("side_") {
            m.manual = true;
            m.cancel();
        }
        let state = m.state();
        if let Some(tx) = &self.live {
            notify(tx, m.live());
        }
        drop(m);
        ctx.announce("dj.decks", state);
        Ok(Value::Null)
    }
}
#[async_trait::async_trait]
impl Engine for Dj {
    fn manifest(&self) -> Manifest {
        let methods = [
            "load",
            "load_stems",
            "load_file",
            "set_stem_gains",
            "play",
            "pause",
            "cue",
            "sync",
            "filters",
            "set_tempo",
            "set_key_lock",
            "set_fader",
            "set_crossfader",
            "media_transport",
            "refresh_outputs",
            "outputs_named",
            "set_cue_level",
            "outputs",
            "set_output",
            "set_preview_output",
            "preview",
            "stop_preview",
            "sample_load",
            "sample_trigger",
            "sample_stop",
            "sample_volume",
            "waveform",
            "listen",
            "loop",
            "jump",
            "scratch",
            "side_load",
            "side_play",
            "side_pause",
            "side_cue",
            "side_fader",
            "side_sync",
            "side_loop",
            "side_move",
            "side_eject",
            "state",
            "transition",
            "cancel_transition",
            "set_auto",
        ]
        .into_iter()
        .chain(FILTERS)
        .map(|name| {
            let mut s = MethodSpec::local(name);
            if Self::remote_action(name) || name == "refresh_outputs" {
                s.allowed.push(OriginKind::Engine);
            }
            if matches!(name, "load" | "cue" | "play") {
                s.allowed.push(OriginKind::Companion)
            }
            if matches!(name, "set_auto" | "transition" | "cancel_transition") {
                s.allowed = vec![OriginKind::Engine];
            }
            if matches!(
                name,
                "load" | "load_file" | "load_stems" | "sample_load" | "side_load" | "preview"
            ) {
                s.timeout_ms = 120000;
            }
            s
        })
        .collect();
        Manifest {
            id: "dj".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods,
            topics: vec![
                "dj.decks".into(),
                "dj.audio".into(),
                "dj.output_changed".into(),
                "dj.outputs_changed".into(),
            ],
            module: Some("dj".parse().unwrap()),
            topic_permissions: Default::default(),
            depends_on: vec!["library".parse().unwrap()],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        let mixer = self.mixer.clone();
        let (tx, mut changes) = watch::channel(false);
        self.live = Some(tx.clone());
        let route = ctx.clone();
        // A slow Genius request must not stall the 10 Hz deck clock.
        tokio::spawn(async move {
            let mut last = false;
            while changes.changed().await.is_ok() {
                let live = *changes.borrow_and_update();
                if live != last {
                    route.ask("genius", "set_live", json!({"live":live})).await;
                    last = live;
                }
            }
            if last {
                route.ask("genius", "set_live", json!({"live":false})).await;
            }
        });
        let preview = self.preview.clone();
        self.tick = Some(tokio::spawn(async move {
            let mut audible = (false, false);
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(100));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let (state, playing, resumable) = {
                    let m = mixer.lock().unwrap();
                    let live = m.live();
                    // Commands can start playback that ends before the next tick.
                    let changed = notify(&tx, live);
                    (
                        (live || changed).then(|| m.state()),
                        live || m.pads.iter().any(|v| v.playing),
                        m.media_paused.is_some(),
                    )
                };
                let playing = playing || preview.lock().unwrap().playing;
                if (playing, resumable) != audible {
                    audible = (playing, resumable);
                    ctx.announce("dj.audio", json!({"playing":playing,"resumable":resumable}));
                }
                if let Some(s) = state {
                    ctx.announce("dj.decks", s);
                }
            }
        }));
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        match self.run(req, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        if let Some(task) = self.monitor.take() {
            task.abort()
        }
        if let Some(tick) = self.tick.take() {
            tick.abort();
        }
        self.main = None;
        self.live = None;
        self.headphones = None;
        *self.mixer.lock().unwrap() = Mixer::default();
        *self.preview.lock().unwrap() = Voice::default();
    }
}
#[cfg(test)]
mod tests;
