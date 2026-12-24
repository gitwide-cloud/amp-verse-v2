pub mod dj_match;
mod mixer;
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
async fn load(ctx: &Ctx, song: String) -> Result<Audio, ApiError> {
    if song.is_empty() {
        return Err(bad());
    }
    let data = match ctx.ask("library", "song", json!({"id":song})).await {
        Outcome::Ok(data) => data,
        Outcome::Error(e) => return Err(e),
    };
    let path = data["path"].as_str().ok_or_else(failed)?.to_owned();
    let samples = tokio::task::spawn_blocking(move || amp_pcm::decode(std::path::Path::new(&path)))
        .await
        .map_err(|_| failed())?
        .map_err(|_| failed())?;
    if samples.len() < 2 {
        return Err(failed());
    }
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
    Ok(Audio {
        parts: None,
        song,
        samples: Arc::new(samples),
        key: prep["key"].as_str().map(str::to_owned),
        bpm: prep["bpm"].as_f64(),
        cues,
    })
}
#[derive(Default)]
pub struct Dj {
    filters: Option<(&'static str, amp_filter_api::Factory)>,
    mixer: Arc<Mutex<Mixer>>,
    preview: Arc<Mutex<Voice>>,
    main: Option<output::Output>,
    headphones: Option<output::Output>,
    media_paused: Arc<Mutex<Option<Vec<bool>>>>,
    main_id: Option<String>,
    preview_id: Option<String>,
    tick: Option<tokio::task::JoinHandle<()>>,
    live: Option<watch::Sender<bool>>,
}
impl Drop for Dj {
    fn drop(&mut self) {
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

    fn open(&mut self, id: String, preview: bool) -> Result<(), ApiError> {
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
        if preview && self.main.is_none() && id != "null" {
            self.open("default".into(), false)?;
        }
        let other = if preview {
            &self.main
        } else {
            &self.headphones
        };
        let active = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ready = active.clone();
        let voice = self.preview.clone();
        let mixer = self.mixer.clone();
        let out = output::open(&id, move |buf| {
            if ready.load(std::sync::atomic::Ordering::Acquire) {
                if preview {
                    if let Ok(mut v) = voice.try_lock() {
                        return mixer::preview_block(&mut v, buf);
                    }
                } else if let Ok(mut m) = mixer.try_lock() {
                    return m.render(buf);
                }
            }
            buf.fill(0.);
        })
        .map_err(|_| if preview { conflict() } else { failed() })?;
        if other.as_ref().is_some_and(|o| output::conflicts(o, &out)) {
            return Err(conflict());
        }
        if preview {
            self.headphones = Some(out);
            self.preview_id = Some(id);
        } else {
            self.main = Some(out);
            self.main_id = Some(id);
        }
        active.store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    fn refresh_outputs(&mut self, ctx: &Ctx) -> Result<Value, ApiError> {
        let devices = output::devices();
        let missing = |id: &String| id != "null" && !devices.contains(id);
        if self.preview_id.as_ref().is_some_and(missing)
            || self.headphones.as_ref().is_some_and(output::Output::failed)
        {
            self.headphones = None;
            self.preview_id = None;
            *self.preview.lock().unwrap() = Voice::default();
        }
        let mut result = Ok(());
        if self.main_id.as_ref().is_some_and(missing)
            || self.main.as_ref().is_some_and(output::Output::failed)
        {
            self.main = None;
            self.main_id = None;
            // Never let a fallback main route leak the cue into the live mix.
            self.headphones = None;
            self.preview_id = None;
            *self.preview.lock().unwrap() = Voice::default();
            result = self.open("default".into(), false);
        }
        ctx.announce(
            "dj.outputs_changed",
            json!({"outputs":devices,"main":self.main_id,"preview":self.preview_id}),
        );
        result.map(|_| Value::Null)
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
        let ai = match req.origin {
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
                | "preview"
                | "stop_preview"
                | "set_auto"
        ) {
            *self.media_paused.lock().unwrap() = None;
        }
        match method {
            "media_transport" => {
                let action = p["action"].as_str().ok_or_else(bad)?;
                if !matches!(action, "play" | "pause" | "stop") {
                    return Err(bad());
                }
                let mut paused = self.media_paused.lock().unwrap();
                if (action == "pause" && paused.is_some()) || (action == "play" && paused.is_none())
                {
                    return Ok(Value::Null);
                }
                let mut mixer = self.mixer.lock().unwrap();
                let mut preview = self.preview.lock().unwrap();
                let Mixer { decks, pads, .. } = &mut *mixer;
                let mut restore = paused.take().unwrap_or_default().into_iter();
                let mut saved = vec![];
                for voice in decks
                    .iter_mut()
                    .chain(pads)
                    .chain(std::iter::once(&mut *preview))
                {
                    saved.push(voice.playing);
                    voice.playing =
                        action == "play" && restore.next() == Some(true) && voice.audio.is_some();
                }
                if action == "pause" {
                    *paused = Some(saved)
                }
                if action == "stop" {
                    mixer.cancel()
                }
                ctx.announce("dj.decks", mixer.state());
                return Ok(Value::Null);
            }
            "refresh_outputs" => return self.refresh_outputs(ctx),
            "outputs" => return Ok(json!(output::devices())),
            "set_output" | "set_preview_output" => {
                let Device { device_id } = parse(p)?;
                self.open(device_id, method == "set_preview_output")?;
                return Ok(Value::Null);
            }
            "preview" => {
                if self.headphones.as_ref().is_none_or(output::Output::failed) {
                    return Err(ApiError::new(
                        ErrorCode::Failed,
                        "Select a headphone output before previewing.",
                    ));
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
                    gains: [1.; 3],
                });
                Some(source)
            }
            "load" => Some(load(ctx, parse::<Load>(p.clone())?.song).await?),
            "sample_load" => Some(load(ctx, parse::<Sample>(p.clone())?.song).await?),
            _ => None,
        };
        if matches!(method, "play" | "sample_trigger")
            && self.main.as_ref().is_none_or(output::Output::failed)
        {
            self.open(
                self.main_id.clone().unwrap_or_else(|| "default".into()),
                false,
            )?;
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
            "transition" => m.schedule(parse(p)?)?,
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
                let gains = [f.vocals, f.backing, f.drums.unwrap_or(1.)];
                let parts = m.decks[f.deck as usize]
                    .audio
                    .as_mut()
                    .and_then(|a| a.parts.as_mut())
                    .ok_or_else(bad)?;
                if (parts.drums.is_some() && f.drums.is_none())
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
            }
            "play" | "pause" => {
                let i = parse::<SelectDeck>(p)?.deck as usize;
                let d = &mut m.decks[i];
                if method == "play" {
                    let end = d.audio.as_ref().ok_or_else(bad)?.frames();
                    if d.pos >= end as f64 {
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
            "cue" => {
                let Cue { deck, index } = parse(p)?;
                let d = &mut m.decks[deck as usize];
                let a = d.audio.as_ref().ok_or_else(bad)?;
                let pos = a.cues.iter().find(|(n, _)| *n == index).ok_or_else(bad)?.1 * RATE;
                if !(0.0..a.frames() as f64).contains(&pos) {
                    return Err(bad());
                }
                d.seek(pos.round());
                // A stopped deck can be auditioned independently. A playing deck's
                // hot cue still jumps in the live mix as it did before headphones.
                if !d.playing && self.headphones.as_ref().is_some_and(|o| !o.failed()) {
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
        if !ai {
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
            "outputs",
            "set_output",
            "set_preview_output",
            "preview",
            "stop_preview",
            "sample_load",
            "sample_trigger",
            "sample_stop",
            "state",
            "transition",
            "cancel_transition",
            "set_auto",
        ]
        .into_iter()
        .chain(FILTERS)
        .map(|name| {
            let mut s = MethodSpec::local(name);
            if Self::remote_action(name) {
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
                "load" | "load_file" | "load_stems" | "sample_load" | "preview"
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
        let paused = self.media_paused.clone();
        self.tick = Some(tokio::spawn(async move {
            let mut audible = (false, false);
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(100));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let (state, playing) = {
                    let m = mixer.lock().unwrap();
                    let live = m.live();
                    // Commands can start playback that ends before the next tick.
                    let changed = notify(&tx, live);
                    (
                        (live || changed).then(|| m.state()),
                        live || m.pads.iter().any(|v| v.playing),
                    )
                };
                let playing = playing || preview.lock().unwrap().playing;
                let resumable = paused.lock().unwrap().is_some();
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
        if let Some(tick) = self.tick.take() {
            tick.abort();
        }
        self.main = None;
        *self.media_paused.lock().unwrap() = None;
        self.live = None;
        self.headphones = None;
        *self.mixer.lock().unwrap() = Mixer::default();
        *self.preview.lock().unwrap() = Voice::default();
    }
}
#[cfg(test)]
mod tests;
