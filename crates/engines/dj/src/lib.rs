pub mod dj_match;
mod mixer;
mod output;
pub mod wire;

use amp_engine_sdk::*;
use mixer::{Audio, Mixer, RATE, Voice};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use wire::*;

fn notify(tx: &watch::Sender<bool>, current: bool) {
    tx.send_if_modified(|previous| std::mem::replace(previous, current) != current);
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
        song,
        samples,
        bpm: prep["bpm"].as_f64(),
        cues,
    })
}
#[derive(Default)]
pub struct Dj {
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
        if let Some(tick) = self.tick.take() {
            tick.abort();
        }
    }
}
impl Dj {
    fn open(&mut self, id: String, preview: bool) -> Result<(), ApiError> {
        if preview {
            if id != "null" && self.main_id.as_deref().unwrap_or("default") == id {
                return Err(bad());
            }
            let voice = self.preview.clone();
            let out = output::open(&id, move |buf| match voice.try_lock() {
                Ok(mut v) => mixer::preview_block(&mut v, buf),
                Err(_) => buf.fill(0.),
            })
            .map_err(|_| failed())?;
            self.headphones = Some(out);
            self.preview_id = Some(id);
        } else {
            if id != "null" && self.preview_id.as_ref() == Some(&id) {
                return Err(bad());
            }
            let mixer = self.mixer.clone();
            let out = output::open(&id, move |buf| match mixer.try_lock() {
                Ok(mut m) => m.render(buf),
                Err(_) => buf.fill(0.),
            })
            .map_err(|_| failed())?;
            self.main = Some(out);
            self.main_id = Some(id);
        }
        Ok(())
    }
    async fn run(&mut self, req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
        let ai = match req.origin {
            Origin::LocalUi | Origin::Companion => false,
            Origin::Engine { engine } if engine.as_str() == "dj.ai" => true,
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
        if method == "state" {
            return Ok(json!(self.mixer.lock().unwrap().state()));
        }
        if ai && method != "set_auto" && self.mixer.lock().unwrap().manual {
            return Err(denied());
        }
        match method {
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
            "load" => {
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
                let reference_phase = reference.pos / RATE * bpm / 60.;
                let d = &mut m.decks[i];
                let pulse = RATE * 60. / (target * matched.pulse_factor);
                let aligned = ((d.pos / pulse - reference_phase.fract()).round().max(0.)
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
                let Filter { deck, hz } = parse(p)?;
                if !(20.0..=20000.).contains(&hz) {
                    return Err(bad());
                }
                m.decks[deck as usize].hz = hz;
            }
            "set_flanger" => {
                let fx: Flanger = parse(p)?;
                m.decks[fx.deck as usize].set_flanger(fx)?;
            }
            "set_reverb" => {
                let fx: Reverb = parse(p)?;
                m.decks[fx.deck as usize]
                    .room
                    .configure(fx.decay_ms, fx.mix)
                    .map_err(|_| bad())?;
            }
            "set_echo" => {
                let fx: Echo = parse(p)?;
                m.decks[fx.deck as usize].set_echo(fx)?;
            }
            "set_lofi" => {
                let fx: LoFi = parse(p)?;
                m.decks[fx.deck as usize].set_lofi(fx)?;
            }
            "set_robot" => {
                let Robot { deck, hz, mix } = parse(p)?;
                if !(20..=2000).contains(&hz) || !(0.0..=1.).contains(&mix) {
                    return Err(bad());
                }
                let voice = &mut m.decks[deck as usize];
                voice.robot_hz = hz;
                voice.robot_mix = mix;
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
            "play",
            "pause",
            "cue",
            "sync",
            "brake",
            "set_tempo",
            "set_key_lock",
            "set_eq",
            "set_filter",
            "set_robot",
            "set_lofi",
            "set_flanger",
            "set_reverb",
            "set_echo",
            "set_fader",
            "set_crossfader",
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
        .map(|name| {
            let mut s = MethodSpec::local(name);
            if matches!(name, "load" | "play" | "pause" | "state") {
                s.allowed.push(OriginKind::Engine);
            }
            if matches!(name, "load" | "cue" | "play") {
                s.allowed.push(OriginKind::Companion)
            }
            if matches!(name, "set_auto" | "transition" | "cancel_transition") {
                s.allowed = vec![OriginKind::Engine];
            }
            if matches!(name, "load" | "sample_load" | "preview") {
                s.timeout_ms = 120000;
            }
            s
        })
        .collect();
        Manifest {
            id: "dj".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            methods,
            topics: vec!["dj.decks".into()],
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
        self.tick = Some(tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(100));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut was_live = false;
            loop {
                interval.tick().await;
                let state = {
                    let m = mixer.lock().unwrap();
                    let live = m.live();
                    notify(&tx, live);
                    let send = live || was_live;
                    was_live = live;
                    send.then(|| m.state())
                };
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
        self.live = None;
        self.headphones = None;
        *self.mixer.lock().unwrap() = Mixer::default();
        *self.preview.lock().unwrap() = Voice::default();
    }
}
#[cfg(test)]
mod tests;
