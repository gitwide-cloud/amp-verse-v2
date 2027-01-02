use super::*;
use std::f32::consts::{FRAC_PI_2, TAU};
pub const RATE: f64 = 48000.;
#[derive(Clone)]
pub struct Parts {
    pub vocals: Option<Arc<Vec<f32>>>,
    pub drums: Option<Arc<Vec<f32>>>,
    pub bass: Option<Arc<Vec<f32>>>,
    pub three: bool,
    pub gains: [f32; 4],
}
/// Peak of each of `buckets` equal parts of interleaved stereo samples.
pub fn overview(samples: &[f32], buckets: usize) -> (Vec<f32>, Vec<f32>) {
    let per = samples.len().div_ceil(buckets).max(2);
    samples
        .chunks(per)
        .map(|chunk| {
            let mut peak = 0f32;
            let mut power = 0f32;
            for sample in chunk {
                let level = sample.abs().min(1.);
                peak = peak.max(level);
                power += level * level;
            }
            (
                (peak * 100.).round() / 100.,
                (power / chunk.len() as f32).sqrt(),
            )
        })
        .unzip()
}
#[derive(Clone)]
pub struct Audio {
    pub stream: Option<Arc<paired::Stream>>,
    pub parts: Option<Parts>,
    pub song: String,
    pub samples: Arc<Vec<f32>>,
    pub key: Option<String>,
    pub bpm: Option<f64>,
    pub cues: Vec<(u16, f64)>,
}
impl Audio {
    pub fn frames(&self) -> usize {
        self.stream
            .as_ref()
            .map_or(self.samples.len() / 2, |s| s.frames())
    }
    fn waiting(&self, pos: f64) -> bool {
        self.stream
            .as_ref()
            .is_some_and(|s| s.waiting(pos as usize))
    }
    fn ready_cue(&self, requested: f64, room: f64) -> f64 {
        let ready =
            |at: f64| at >= 0. && at + room < self.frames() as f64 && !self.waiting(at + room);
        if ready(requested) {
            return requested;
        }
        self.cues
            .iter()
            .map(|(_, seconds)| (seconds * RATE).round())
            .filter(|&at| at < requested && ready(at))
            .fold(0., f64::max)
    }
    pub fn overview(&self, buckets: usize) -> (Vec<f32>, Vec<f32>) {
        let Some(stream) = &self.stream else {
            return overview(&self.samples, buckets);
        };
        let per = (self.frames() * 2).div_ceil(buckets).max(2);
        let mut peaks = vec![0f32; buckets];
        let mut energy = vec![0f32; buckets];
        for (i, x) in stream.samples().take(buckets * per).enumerate() {
            peaks[i / per] = peaks[i / per].max(x.abs());
            energy[i / per] += x * x;
        }
        for x in &mut energy {
            *x = (*x / per as f32).sqrt()
        }
        (peaks, energy)
    }
    fn read(&self, pos: f64) -> [f32; 2] {
        if pos < 0. || pos >= self.frames() as f64 {
            return [0.; 2];
        }
        let frame = pos as usize;
        let next = (frame + 1).min(self.frames() - 1);
        let mix = |f: usize| {
            if let Some(stream) = &self.stream {
                return stream.frame(f);
            }
            let original = [self.samples[2 * f], self.samples[2 * f + 1]];
            let Some(parts) = &self.parts else {
                return original;
            };
            let [voice, backing, drums, bass] = parts.gains;
            if voice == backing
                && (parts.bass.is_none() || bass == backing)
                && (!parts.three || drums == backing)
            {
                return original.map(|s| s * backing);
            }
            let onset = if parts.three && parts.drums.is_none() {
                amp_pcm::live::attack(&self.samples, f)
            } else {
                0.
            };
            let live = if parts.vocals.is_none() && voice != backing {
                amp_pcm::live::vocal(&self.samples, f) * (1. - onset)
            } else {
                0.
            };
            std::array::from_fn(|ch| {
                let i = 2 * f + ch;
                let vocal = parts.vocals.as_ref().map_or(live, |v| v[i]);
                let drum = parts.drums.as_ref().map_or(original[ch] * onset, |d| d[i]);
                // Melody is the original less the three isolated parts. Unity
                // gain preserves the original samples and avoids a fifth deck buffer.
                original[ch] * backing
                    + vocal * (voice - backing)
                    + drum * (drums - backing)
                    + parts.bass.as_ref().map_or(0., |v| v[i] * (bass - backing))
            })
        };
        let a = mix(frame);
        if pos.fract() == 0. {
            return a;
        }
        let b = mix(next);
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * pos.fract() as f32)
    }
}
// Two overlapping grains keep the pitch fixed while the source clock changes speed.
#[derive(Default)]
struct Stretch {
    age: usize,
    left: f64,
    right: f64,
}
impl Stretch {
    const HOP: usize = 1024;
    fn read(&mut self, audio: &Audio, pos: f64) -> [f32; 2] {
        if self.age == 0 {
            self.left = pos - Self::HOP as f64;
            self.right = pos;
        }
        if self.age == Self::HOP {
            self.left = self.right;
            self.age = 0;
            // Align adjacent grains by stereo waveform distance around the requested source time.
            let cost = |offset: i32| {
                let mut error = 0.;
                for n in (0..256).step_by(8) {
                    let a = audio.read(self.left + (n + Self::HOP) as f64);
                    let b = audio.read(pos + f64::from(offset) + n as f64);
                    error += (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
                }
                error + 0.0000001 * (offset as f32).powi(2)
            };
            let mut best = 0;
            let mut min = cost(0);
            for step in [16, 1] {
                let center = best;
                for d in -16..=16 {
                    let offset = center + step * d;
                    let error = cost(offset);
                    if error < min {
                        min = error;
                        best = offset;
                    }
                }
            }
            self.right = pos + f64::from(best);
        }
        let a = audio.read(self.left + (self.age + Self::HOP) as f64);
        let b = audio.read(self.right + self.age as f64);
        let blend = (FRAC_PI_2 * self.age as f32 / Self::HOP as f32)
            .sin()
            .powi(2);
        self.age += 1;
        std::array::from_fn(|ch| a[ch] + (b[ch] - a[ch]) * blend)
    }
}

#[derive(Default)]
pub struct Delay {
    frames: Vec<[f32; 2]>,
    pos: usize,
    ready: bool,
    pub ms: u32,
    pub feedback: f32,
    pub mix: f32,
}
impl Delay {
    pub fn clear(&mut self) {
        self.pos = 0;
        self.ready = false;
    }
    pub fn process(&mut self, pair: &mut [f32; 2]) {
        if self.mix == 0. {
            return;
        }
        let slot = &mut self.frames[self.pos];
        for ch in 0..2 {
            let delayed = if self.ready { slot[ch] } else { 0. };
            slot[ch] = pair[ch] + delayed * self.feedback;
            pair[ch] += delayed * self.mix;
        }
        self.pos += 1;
        if self.pos == self.frames.len() {
            self.pos = 0;
            self.ready = true;
        }
    }
}
impl Delay {
    pub fn configure(
        &mut self,
        delay_ms: u32,
        feedback: f32,
        mix: f32,
    ) -> Result<(), &'static str> {
        if !(1..=2000).contains(&delay_ms)
            || !(0.0..=0.95).contains(&feedback)
            || !(0.0..=1.).contains(&mix)
        {
            return Err("Invalid effect settings.");
        }
        let delay = self;
        if delay.ms != delay_ms || mix == 0. {
            delay.clear();
        }
        if mix > 0. {
            delay
                .frames
                .resize(delay_ms as usize * (RATE as usize / 1000), [0.; 2]);
        }
        delay.ms = delay_ms;
        delay.feedback = feedback;
        delay.mix = mix;
        Ok(())
    }
}

impl Delay {
    pub fn new() -> Self {
        Self {
            ms: 250,
            ..Default::default()
        }
    }
}

struct Scratch {
    target: f64,
    remaining: u32,
    touched: std::time::Instant,
}

pub struct Voice {
    scratch: Option<Scratch>,
    pub audio: Option<Audio>,
    pub playing: bool,
    brake_left: u32,
    brake_total: u32,
    pub pos: f64,
    pub rate: f64,
    pub locked: bool,
    pub fader: f32,
    pub eq: [f32; 3],
    pub hz: f32,
    pub high_pass: bool,
    pub effects: Option<Box<dyn amp_filter_api::Processor>>,
    echo: Delay,
    low: [f32; 2],
    high: [f32; 2],
    filter: [f32; 2],
    stretch: Stretch,
}
impl Default for Voice {
    fn default() -> Self {
        Self {
            audio: None,
            playing: false,
            scratch: None,
            brake_left: 0,
            brake_total: 0,
            pos: 0.,
            rate: 1.,
            locked: false,
            fader: 1.,
            eq: [0.; 3],
            hz: 20000.,
            high_pass: false,
            effects: None,
            echo: Delay::new(),
            low: [0.; 2],
            high: [0.; 2],
            filter: [0.; 2],
            stretch: Stretch::default(),
        }
    }
}
impl Voice {
    /// A loop or jump length in frames for `beats` at this deck's song tempo.
    pub fn beat_frames(&self, beats: f64) -> Option<f64> {
        let bpm = self.audio.as_ref()?.bpm?;
        Some(beats * 60. / bpm * RATE)
    }
    pub fn load(&mut self, audio: Audio) {
        *self = Self {
            audio: Some(audio),
            ..Default::default()
        };
    }
    pub fn brake(&mut self, ms: u32) -> Result<(), ApiError> {
        if !self.playing || !(10..=5000).contains(&ms) {
            return Err(bad());
        }
        if self.brake_left == 0 {
            self.brake_total = ms * (RATE as u32 / 1000);
            self.brake_left = self.brake_total;
            self.stretch = Stretch::default();
        }
        Ok(())
    }
    // Keep transport intent intact, including on a cued deck or during auto mix.
    pub fn scratch(&mut self, delta: f64, release: bool) {
        let end = self
            .audio
            .as_ref()
            .map_or(0, Audio::frames)
            .saturating_sub(1) as f64;
        let target =
            (self.scratch.as_ref().map_or(self.pos, |s| s.target) + delta * RATE).clamp(0., end);
        if release {
            if self.scratch.take().is_some() {
                self.pos = target;
            }
            return;
        }
        self.stretch = Stretch::default();
        self.brake_left = 0;
        self.scratch = Some(Scratch {
            target,
            // Bridge uneven touch updates (including 30 Hz) without inserting silence.
            remaining: (RATE * 0.05) as u32,
            touched: std::time::Instant::now(),
        });
    }
    pub fn stop_stream(&mut self) {
        if self
            .audio
            .as_ref()
            .and_then(|a| a.stream.as_ref())
            .is_some_and(|s| s.loading())
        {
            self.pause();
            self.audio = None;
        }
    }
    pub fn pause(&mut self) {
        self.scratch = None;
        self.playing = false;
        self.brake_left = 0;
    }
    // An opening cue must never hold up playback for a remote decoder.
    pub fn start_at(&mut self, seconds: f64) {
        let pos = (seconds * RATE).round();
        self.seek(self.audio.as_ref().map_or(0., |a| a.ready_cue(pos, RATE)));
    }
    pub fn seek(&mut self, pos: f64) {
        self.brake_left = 0;
        self.scratch = None;
        self.pos = pos;
        self.low = [0.; 2];
        self.high = [0.; 2];
        self.filter = [0.; 2];
        if let Some(f) = &mut self.effects {
            f.clear();
        }
        self.echo.clear();
        self.stretch = Stretch::default();
    }
    pub fn state(&self) -> DeckState {
        let stream = self.audio.as_ref().and_then(|a| a.stream.as_ref());
        // Retries can start while the deck still has playable PCM. Only a waiting
        // transport is silent at its current position (see frame below).
        let buffering = self.playing && stream.is_some_and(|s| s.waiting(self.pos as usize));
        let fx = self
            .effects
            .as_ref()
            .map(|f| f.settings())
            .unwrap_or_default();
        DeckState {
            song: self
                .audio
                .as_ref()
                .filter(|a| !a.stream.as_ref().is_some_and(|s| s.failed()))
                .map(|a| a.song.clone()),
            stem_gains: self
                .audio
                .as_ref()
                .and_then(|a| a.parts.as_ref())
                .map(|p| {
                    p.gains[..if p.bass.is_some() {
                        4
                    } else if p.three {
                        3
                    } else {
                        2
                    }]
                        .to_vec()
                })
                .unwrap_or_default(),
            playing: self.playing,
            brake_remaining_ms: self.brake_left.div_ceil(RATE as u32 / 1000),
            seconds: self.pos / RATE,
            duration: self.audio.as_ref().map_or(0, Audio::frames) as f64 / RATE,
            bpm: self.audio.as_ref().and_then(|a| a.bpm),
            rate: self.rate,
            key_lock: self.locked,
            eq: self.eq,
            fader: self.fader,
            filter_hz: self.hz,
            filter_high_pass: self.high_pass,
            auto_tune_strength: fx.auto_tune_strength,
            auto_tune_key: self.audio.as_ref().and_then(|a| a.key.clone()),
            robot_hz: fx.robot_hz,
            robot_mix: fx.robot_mix,
            flanger_rate_hz: fx.flanger_rate_hz,
            flanger_depth_ms: fx.flanger_depth_ms,
            flanger_mix: fx.flanger_mix,
            reverb_decay_ms: fx.reverb_decay_ms,
            reverb_mix: fx.reverb_mix,
            echo_delay_ms: self.echo.ms,
            echo_feedback: self.echo.feedback,
            echo_mix: self.echo.mix,
            lofi_bits: fx.lofi_bits,
            lofi_hold_frames: fx.lofi_hold_frames,
            lofi_mix: fx.lofi_mix,
            level: if buffering { 0. } else { self.level() },
            reconnecting: stream.is_some_and(|s| s.reconnecting()),
            buffering,
        }
    }
    /// Loudness just ahead of the playhead after the channel fader, 0 to 1, for the meters.
    pub fn level(&self) -> f32 {
        let Some(audio) = self.audio.as_ref().filter(|_| self.playing) else {
            return 0.;
        };
        let start = (self.pos as usize).min(audio.frames()) * 2;
        if let Some(s) = &audio.stream {
            let peak = (start / 2..(start / 2 + 2048).min(s.frames()))
                .flat_map(|f| s.frame(f))
                .fold(0f32, |m, x| m.max(x.abs()));
            return (peak * self.fader).min(1.);
        }
        let end = (start + 4096).min(audio.samples.len());
        let peak = audio.samples[start..end]
            .iter()
            .fold(0f32, |m, x| m.max(x.abs()));
        (peak * self.fader).min(1.)
    }
    fn frame(&mut self) -> [f32; 2] {
        if self
            .audio
            .as_ref()
            .and_then(|a| a.stream.as_ref())
            .is_some_and(|s| s.failed())
        {
            self.pause();
            return [0.; 2];
        }
        if self.audio.as_ref().is_some_and(|a| a.waiting(self.pos)) {
            return [0.; 2];
        }
        if let Some(s) = &mut self.scratch {
            if s.remaining == 0 || s.target == self.pos {
                return [0.; 2];
            }
            let sample = self.audio.as_ref().map_or([0.; 2], |a| a.read(self.pos));
            self.pos += (s.target - self.pos) / f64::from(s.remaining);
            let gain = (s.remaining as f32 / 96.).min(1.);
            s.remaining -= 1;
            return sample.map(|v| v * gain);
        }
        if !self.playing {
            return [0.; 2];
        }
        let Some(audio) = self.audio.as_ref() else {
            return [0.; 2];
        };
        let end = audio.frames() as f64;
        let pair = if self.brake_left == 0 && self.locked && self.rate != 1. {
            self.stretch.read(audio, self.pos)
        } else {
            audio.read(self.pos)
        };
        if self.brake_left > 0 {
            // Integrate the linear slowdown at each frame midpoint.
            self.pos +=
                self.rate * (f64::from(self.brake_left) - 0.5) / f64::from(self.brake_total);
            self.brake_left -= 1;
            if self.brake_left == 0 {
                self.pause();
            }
        } else {
            self.pos += self.rate;
        }
        if self.pos >= end {
            self.pause();
            self.pos = end;
        }
        pair
    }
}
// Port of v1's 200 Hz/2 kHz band split, dB gains and cutoff filter.
#[derive(Clone, Copy)]
struct Gains {
    eq: [f32; 3],
    cutoff: f32,
}
fn alpha(hz: f32) -> f32 {
    1. - (-TAU * hz / RATE as f32).exp()
}
impl Voice {
    fn gains(&self) -> Gains {
        Gains {
            eq: self.eq.map(|db| 10f32.powf(db.clamp(-24., 12.) / 20.)),
            cutoff: alpha(self.hz),
        }
    }
    pub fn set_echo(&mut self, fx: Echo) -> Result<(), ApiError> {
        self.echo
            .configure(fx.delay_ms, fx.feedback, fx.mix)
            .map_err(|_| bad())
    }
    fn filtered(&mut self, g: Gains) -> [f32; 2] {
        if !self.playing && self.scratch.is_none() {
            return [0.; 2];
        }
        // Fade the last 5 ms including delay tails.
        let brake_gain = if self.brake_left == 0 {
            1.
        } else {
            ((self.brake_left - 1) as f32 / (RATE as f32 * 0.005)).min(1.)
        };
        let frame = self.frame();
        let mut pair: [f32; 2] = std::array::from_fn(|ch| {
            self.low[ch] += alpha(200.) * (frame[ch] - self.low[ch]);
            self.high[ch] += alpha(2000.) * (frame[ch] - self.high[ch]);
            let value = self.low[ch] * g.eq[0]
                + (self.high[ch] - self.low[ch]) * g.eq[1]
                + (frame[ch] - self.high[ch]) * g.eq[2];
            self.filter[ch] += g.cutoff * (value - self.filter[ch]);
            if self.high_pass {
                value - self.filter[ch]
            } else if self.hz >= 20000. {
                value
            } else {
                self.filter[ch]
            }
        });
        if let Some(f) = &mut self.effects {
            pair = f.before_echo(pair);
        }
        self.echo.process(&mut pair);
        if let Some(f) = &mut self.effects {
            pair = f.after_echo(pair);
        }
        pair.map(|s| s * self.fader * brake_gain)
    }
}
struct Fade {
    stem_blend: bool,
    festival: bool,
    incoming: usize,
    filter: crate::wire::TransitionFilter,
    at: f64,
    cue: f64,
    frames: usize,
    elapsed: usize,
}
pub struct Mixer {
    /// Saved transport flags while Android media controls own the pause.
    pub media_paused: Option<Vec<bool>>,
    pub decks: [Voice; 2],
    pub cross: f32,
    pub manual: bool,
    pub pads: [Voice; 9],
    /// Pro decks 3 to 6, mixed after the crossfader.
    pub side: [Voice; 4],
    /// Each side deck's loop: (start, end) in frames, and its length in beats.
    pub side_loop: [Option<(f64, f64, u8)>; 4],
    pub deck_loop: [Option<(f64, f64, u8)>; 2],
    /// Sampler level, 0 to 1 (`sample_volume`). Applied on top of the pads' fixed 0.7 headroom.
    pub pad_gain: f32,
    fade: Option<Fade>,
}
impl Default for Mixer {
    fn default() -> Self {
        Self {
            media_paused: None,
            decks: Default::default(),
            pads: Default::default(),
            side: Default::default(),
            side_loop: [None; 4],
            deck_loop: [None; 2],
            pad_gain: 1.,
            manual: true,
            cross: 0.,
            fade: None,
        }
    }
}
impl Mixer {
    pub fn state(&self) -> State {
        State {
            a: self.decks[0].state(),
            b: self.decks[1].state(),
            side: (0..4)
                .map(|i| crate::wire::SideState {
                    slot: i as u8 + 3,
                    deck: self.side[i].state(),
                    loop_beats: self.side_loop[i].map_or(0, |l| l.2),
                })
                .collect(),
            loops: self.deck_loop.map(|l| l.map_or(0, |l| l.2)),
            manual: self.manual,
            crossfader: self.cross,
            scheduled: self.fade.as_ref().is_some_and(|f| f.elapsed == 0),
            transitioning: self.transitioning(),
        }
    }
    pub fn transitioning(&self) -> bool {
        self.fade.as_ref().is_some_and(|f| f.elapsed > 0)
    }
    pub fn cancel(&mut self) {
        if let Some(f) = self.fade.take().filter(|f| f.elapsed > 0) {
            self.shape(f.filter, 1 - f.incoming, f.incoming, 0., false, true);
        }
    }
    pub fn schedule(&mut self, t: Transition, blend: &str) -> Result<(), ApiError> {
        let incoming = t.deck as usize;
        let a = &self.decks[1 - incoming];
        let b = &self.decks[incoming];
        let at = (t.at_seconds * RATE).round();
        let cue = (t.cue_seconds * RATE).round();
        if !a.playing
            || b.playing
            || !(0.0..=120.).contains(&t.duration)
            || !(0.0..a.audio.as_ref().ok_or_else(bad)?.frames() as f64).contains(&at)
            || !(0.0..b.audio.as_ref().ok_or_else(bad)?.frames() as f64).contains(&cue)
        {
            return Err(bad());
        }
        let frames = (t.duration * RATE).round() as usize;
        let remaining =
            ((a.audio.as_ref().unwrap().frames() as f64 - at.max(a.pos)) / a.rate).ceil() as usize;
        // Metadata can overstate the decoded duration. Keep the incoming deck
        // playing long enough to prepare its own exit after the handoff.
        let incoming_frames =
            ((b.audio.as_ref().unwrap().frames() as f64 - cue) / b.rate).ceil() as usize;
        let frames = frames.min(incoming_frames / 2);
        let stem_blend = matches!(blend, "festival" | "mashup")
            && self.decks.iter().all(|d| {
                d.audio
                    .as_ref()
                    .and_then(|a| a.parts.as_ref())
                    .is_some_and(|p| p.vocals.is_some())
            });
        self.fade = Some(Fade {
            stem_blend,
            festival: blend == "festival",
            incoming,
            filter: t.filter,
            at: at.round(),
            cue,
            frames: frames.min(remaining).max(1),
            elapsed: 0,
        });
        Ok(())
    }
    fn advance(&mut self) {
        if self.decks.iter().any(|d| d.scratch.is_some()) {
            return;
        }
        let Some(f) = self.fade.as_mut() else { return };
        let incoming = f.incoming;
        let from = 1 - incoming;
        if self.decks[incoming]
            .audio
            .as_ref()
            .and_then(|a| a.stream.as_ref())
            .is_some_and(|s| s.failed())
        {
            let filter = f.filter;
            self.decks[incoming].pause();
            self.cross = if from == 0 { -1. } else { 1. };
            self.fade = None;
            self.shape(filter, from, incoming, 0., false, true);
            return;
        }
        if self.decks[from].pos < f.at && self.decks[from].playing {
            return;
        }
        let to = &self.decks[incoming];
        // A remote drop can still be decoding when the outgoing song reaches its exit.
        if f.elapsed == 0
            && f.cue > 0.
            && let Some(audio) = &to.audio
        {
            f.cue = audio.ready_cue(f.cue, (f.frames as f64).min(RATE));
        }
        if to
            .audio
            .as_ref()
            .is_some_and(|a| a.waiting(if f.elapsed == 0 { f.cue } else { to.pos }))
        {
            return;
        }
        if f.elapsed == 0 {
            self.decks[incoming].seek(f.cue);
            self.decks[incoming].playing = true;
        }
        f.elapsed += 1;
        let sign = if incoming == 1 { 1. } else { -1. };
        let p = f.elapsed as f32 / f.frames as f32;
        self.cross = sign * (2. * p - 1.);
        let (filter, first, done) = (f.filter, f.elapsed == 1, f.elapsed == f.frames);
        if done {
            self.decks[from].pause();
            self.fade = None;
        }
        self.shape(filter, from, incoming, p, first, done);
    }
    /// The transition filter at progress `p` (0 to 1); everything is put back when the blend ends.
    fn shape(
        &mut self,
        filter: crate::wire::TransitionFilter,
        from: usize,
        to: usize,
        p: f32,
        first: bool,
        done: bool,
    ) {
        use crate::wire::TransitionFilter::*;
        let set = |v: &mut Voice, knob: f32| {
            v.hz = amp_pcm::filter_hz(knob);
            v.high_pass = knob > 0.;
        };
        match filter {
            Off => return,
            LowPass => set(&mut self.decks[from], -0.85 * p),
            HighPass => set(&mut self.decks[from], 0.8 * p),
            Sweep => {
                set(&mut self.decks[from], 0.8 * p);
                set(&mut self.decks[to], -0.8 * (1. - p));
            }
            EchoOut => {
                if first {
                    let _ = self.decks[from].echo.configure(375, 0.55, 0.45);
                }
            }
        }
        if done {
            for v in &mut self.decks {
                set(v, 0.);
            }
            if filter == EchoOut {
                let _ = self.decks[from].echo.configure(375, 0., 0.);
            }
        }
    }
    pub fn render(&mut self, buf: &mut [f32]) {
        // A stopped outgoing voice normally triggers the next deck immediately.
        // A media pause freezes the entire mix, including any pending handoff.
        if self.media_paused.is_some() {
            buf.fill(0.);
            return;
        }
        // Recover if the client disappears with a finger down.
        for deck in &mut self.decks {
            if deck
                .scratch
                .as_ref()
                .is_some_and(|s| s.touched.elapsed().as_secs() >= 2)
            {
                deck.scratch = None;
            }
        }
        let mut gains = self.decks.each_ref().map(Voice::gains);
        let mut hz = self.decks.each_ref().map(|d| d.hz);
        for pair in buf.as_chunks_mut::<2>().0 {
            self.advance();
            let phase = (self.cross + 1.) * 0.5 * FRAC_PI_2;
            for (d, l) in self.decks.iter_mut().zip(self.deck_loop) {
                if let Some((start, end, _)) = l
                    && d.playing
                    && d.scratch.is_none()
                    && d.pos >= end
                {
                    d.seek(start);
                }
            }
            let blend = self.fade.as_ref().filter(|f| f.stem_blend && f.elapsed > 0);
            let mut sample = |i: usize| {
                let d = &mut self.decks[i];
                if hz[i] != d.hz {
                    hz[i] = d.hz;
                    gains[i].cutoff = alpha(d.hz);
                }
                let Some(f) = blend else {
                    return d.filtered(gains[i]);
                };
                let p = f.elapsed as f32 / f.frames as f32;
                let Some(parts) = d.audio.as_mut().and_then(|a| a.parts.as_mut()) else {
                    return d.filtered(gains[i]);
                };
                // Keep the incoming backing under one vocal, or clear both vocals for the drop.
                let saved = parts.gains;
                if i == f.incoming {
                    parts.gains[0] *= (4. * p - 3.).max(0.);
                } else if f.festival {
                    parts.gains[0] *= (1. - 4. * p).max(0.);
                } else {
                    parts.gains[1..]
                        .iter_mut()
                        .for_each(|g| *g *= (1. - 3. * p).max(0.));
                    parts.gains[0] *= (4. - 5. * p).clamp(0., 1.);
                }
                let frame = d.filtered(gains[i]);
                if let Some(parts) = d.audio.as_mut().and_then(|a| a.parts.as_mut()) {
                    parts.gains = saved;
                }
                frame
            };
            let a = sample(0);
            let b = sample(1);
            let mut mixed =
                std::array::from_fn::<_, 2, _>(|i| a[i] * phase.cos() + b[i] * phase.sin());
            for (i, v) in self.side.iter_mut().enumerate() {
                if !v.playing {
                    continue;
                }
                if let Some((start, end, _)) = self.side_loop[i]
                    && v.pos >= end
                {
                    v.seek(start);
                }
                let g = v.gains();
                let s = v.filtered(g);
                for c in 0..2 {
                    mixed[c] += s[c];
                }
            }
            for pad in &mut self.pads {
                if pad.playing {
                    let sample = pad.frame();
                    for i in 0..2 {
                        mixed[i] += sample[i] * 0.7 * self.pad_gain;
                    }
                }
            }
            *pair = mixed.map(|v| v.clamp(-1., 1.));
        }
    }
    pub fn live(&self) -> bool {
        self.decks.iter().chain(&self.side).any(|d| d.playing)
    }
}
pub fn preview_block(voice: &mut Voice, buf: &mut [f32]) {
    for pair in buf.as_chunks_mut::<2>().0 {
        *pair = voice.frame();
    }
}

#[cfg(test)]
mod peak_tests {
    #[test]
    fn scratch_moves_both_ways_and_preserves_transport() {
        use super::*;
        let mut d = Voice::default();
        d.load(Audio {
            stream: None,
            parts: None,
            song: "test".into(),
            samples: Arc::new((0..96000).map(|i| i as f32 / 96000.).collect()),
            key: None,
            bpm: None,
            cues: vec![],
        });
        d.playing = true;
        d.seek(RATE / 2.);
        d.scratch(0., false);
        assert_eq!(d.frame(), [0.; 2]);
        d.scratch(-0.25, false);
        let first = d.frame()[0];
        for _ in 1..1600 {
            let sample = d.frame()[0];
            assert!(sample > 0. && sample < first);
        }
        d.scratch(-0.01, false);
        for _ in 0..1600 {
            assert!(d.frame()[0] > 0.);
        }
        d.scratch(0.01, false);
        for _ in 0..2400 {
            d.frame();
        }
        assert_eq!(d.frame(), [0.; 2]);
        d.scratch(0., true);
        assert_eq!(d.pos, RATE / 4.);
        assert!(d.playing);
        d.pause();
        d.scratch(0.25, false);
        let first = d.frame()[0];
        assert!(d.frame()[0] > first);
        d.scratch(0., true);
        assert_eq!(d.pos, RATE / 2.);
        assert!(!d.playing);
    }

    #[test]
    fn peaks_split_the_song_into_buckets() {
        let s: Vec<f32> = (0..800).map(|i| if i < 400 { 0.5 } else { -1. }).collect();
        assert_eq!(super::overview(&s, 4).0, vec![0.5, 0.5, 1., 1.]);
        assert_eq!(super::overview(&[-1.5, 2.], 16).0, vec![1.]);
        assert_eq!(
            super::overview(&[1., 0., 0., 0., 1., 1., 1., 1.], 2).1,
            vec![0.5, 1.]
        );
    }
}
