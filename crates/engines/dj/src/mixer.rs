use super::*;
use std::f32::consts::{FRAC_PI_2, TAU};
pub const RATE: f64 = 48000.;
pub struct Audio {
    pub song: String,
    pub samples: Vec<f32>,
    pub bpm: Option<f64>,
    pub cues: Vec<(u16, f64)>,
}
impl Audio {
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }
    fn read(&self, pos: f64) -> [f32; 2] {
        if pos < 0. || pos >= self.frames() as f64 {
            return [0.; 2];
        }
        let frame = pos as usize;
        let next = (frame + 1).min(self.frames() - 1);
        std::array::from_fn(|i| {
            let a = self.samples[frame * 2 + i];
            a + (self.samples[next * 2 + i] - a) * pos.fract() as f32
        })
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
struct Sweep {
    frames: Vec<[f32; 2]>,
    pos: usize,
    phase: f64,
    rate: f32,
    depth: f32,
    mix: f32,
}
impl Sweep {
    fn clear(&mut self) {
        self.frames.fill([0.; 2]);
        self.pos = 0;
        self.phase = 0.;
    }
    fn process(&mut self, pair: &mut [f32; 2]) {
        if self.mix == 0. {
            return;
        }
        let sweep = 0.5 * (1. - (std::f64::consts::TAU * self.phase).cos());
        let delay = (1. + sweep * f64::from(self.depth)) * RATE / 1000.;
        let n = self.frames.len();
        let near = (self.pos + n - delay as usize) % n;
        let far = (near + n - 1) % n;
        self.frames[self.pos] = *pair;
        for (ch, sample) in pair.iter_mut().enumerate() {
            let a = self.frames[near][ch];
            let wet = a + (self.frames[far][ch] - a) * delay.fract() as f32;
            *sample += (wet - *sample) * self.mix;
        }
        self.pos = (self.pos + 1) % n;
        self.phase = (self.phase + f64::from(self.rate) / RATE).fract();
    }
}
#[derive(Default)]
struct Delay {
    frames: Vec<[f32; 2]>,
    pos: usize,
    ready: bool,
    ms: u32,
    feedback: f32,
    mix: f32,
}
impl Delay {
    fn clear(&mut self) {
        self.pos = 0;
        self.ready = false;
    }
    fn process(&mut self, pair: &mut [f32; 2]) {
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
pub struct Voice {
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
    pub robot_hz: u32,
    pub robot_mix: f32,
    robot_phase: u32,
    flanger: Sweep,
    pub room: amp_pcm::Room,
    echo: Delay,
    lofi_bits: u8,
    lofi_hold: u8,
    lofi_mix: f32,
    remaining: u8,
    held: [f32; 2],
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
            brake_left: 0,
            brake_total: 0,
            pos: 0.,
            rate: 1.,
            locked: false,
            fader: 1.,
            eq: [0.; 3],
            hz: 20000.,
            robot_hz: 100,
            robot_mix: 0.,
            robot_phase: 0,
            flanger: Sweep {
                rate: 0.5,
                depth: 4.,
                ..Default::default()
            },
            room: Default::default(),
            echo: Delay {
                ms: 250,
                ..Default::default()
            },
            lofi_bits: 8,
            lofi_hold: 3,
            lofi_mix: 0.,
            remaining: 0,
            held: [0.; 2],
            low: [0.; 2],
            high: [0.; 2],
            filter: [0.; 2],
            stretch: Stretch::default(),
        }
    }
}
impl Voice {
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
    pub fn pause(&mut self) {
        self.playing = false;
        self.brake_left = 0;
    }
    pub fn seek(&mut self, pos: f64) {
        self.brake_left = 0;
        self.pos = pos;
        self.low = [0.; 2];
        self.high = [0.; 2];
        self.filter = [0.; 2];
        self.robot_phase = 0;
        self.flanger.clear();
        self.room.clear();
        self.echo.clear();
        self.remaining = 0;
        self.stretch = Stretch::default();
    }
    pub fn state(&self) -> DeckState {
        DeckState {
            song: self.audio.as_ref().map(|a| a.song.clone()),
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
            robot_hz: self.robot_hz,
            robot_mix: self.robot_mix,
            flanger_rate_hz: self.flanger.rate,
            flanger_depth_ms: self.flanger.depth,
            flanger_mix: self.flanger.mix,
            reverb_decay_ms: self.room.decay_ms(),
            reverb_mix: self.room.mix(),
            echo_delay_ms: self.echo.ms,
            echo_feedback: self.echo.feedback,
            echo_mix: self.echo.mix,
            lofi_bits: self.lofi_bits,
            lofi_hold_frames: self.lofi_hold,
            lofi_mix: self.lofi_mix,
        }
    }
    fn frame(&mut self) -> [f32; 2] {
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
    pub fn set_flanger(&mut self, fx: Flanger) -> Result<(), ApiError> {
        if !(0.05..=5.).contains(&fx.rate_hz)
            || !(0.0..=9.).contains(&fx.depth_ms)
            || !(0.0..=1.).contains(&fx.mix)
        {
            return Err(bad());
        }
        let f = &mut self.flanger;
        if fx.mix == 0. {
            f.clear();
        } else {
            // Maximum 10 ms delay plus one interpolation frame.
            f.frames.resize(RATE as usize / 100 + 1, [0.; 2]);
        }
        f.rate = fx.rate_hz;
        f.depth = fx.depth_ms;
        f.mix = fx.mix;
        Ok(())
    }
    pub fn set_echo(&mut self, fx: Echo) -> Result<(), ApiError> {
        if !(1..=2000).contains(&fx.delay_ms)
            || !(0.0..=0.95).contains(&fx.feedback)
            || !(0.0..=1.).contains(&fx.mix)
        {
            return Err(bad());
        }
        let delay = &mut self.echo;
        if delay.ms != fx.delay_ms || fx.mix == 0. {
            delay.clear();
        }
        if fx.mix > 0. {
            delay
                .frames
                .resize(fx.delay_ms as usize * (RATE as usize / 1000), [0.; 2]);
        }
        delay.ms = fx.delay_ms;
        delay.feedback = fx.feedback;
        delay.mix = fx.mix;
        Ok(())
    }
    pub fn set_lofi(&mut self, fx: LoFi) -> Result<(), ApiError> {
        if !(2..=16).contains(&fx.bits)
            || !(1..=48).contains(&fx.hold_frames)
            || !(0.0..=1.).contains(&fx.mix)
        {
            return Err(bad());
        }
        self.lofi_bits = fx.bits;
        self.lofi_hold = fx.hold_frames;
        self.lofi_mix = fx.mix;
        self.remaining = 0;
        Ok(())
    }
    fn filtered(&mut self, g: Gains) -> [f32; 2] {
        if !self.playing {
            return [0.; 2];
        }
        // Fade the last 5 ms including delay tails.
        let brake_gain = if self.brake_left == 0 {
            1.
        } else {
            ((self.brake_left - 1) as f32 / (RATE as f32 * 0.005)).min(1.)
        };
        let frame = self.frame();
        let mut gain = 1.;
        if self.robot_mix > 0. {
            // Advance once per output frame, independent of the source playback rate.
            let carrier = (TAU * self.robot_phase as f32 / RATE as f32).cos();
            self.robot_phase = (self.robot_phase + self.robot_hz) % RATE as u32;
            gain *= 1. - self.robot_mix + self.robot_mix * carrier;
        }
        let mut pair: [f32; 2] = std::array::from_fn(|ch| {
            self.low[ch] += alpha(200.) * (frame[ch] - self.low[ch]);
            self.high[ch] += alpha(2000.) * (frame[ch] - self.high[ch]);
            let value = self.low[ch] * g.eq[0]
                + (self.high[ch] - self.low[ch]) * g.eq[1]
                + (frame[ch] - self.high[ch]) * g.eq[2];
            self.filter[ch] += g.cutoff * (value - self.filter[ch]);
            gain * if self.hz >= 20000. {
                value
            } else {
                self.filter[ch]
            }
        });
        if self.lofi_mix > 0. {
            if self.remaining == 0 {
                let scale = (1u32 << (self.lofi_bits - 1)) as f32;
                self.held = pair.map(|s| (s * scale).round().clamp(-scale, scale - 1.) / scale);
                self.remaining = self.lofi_hold;
            }
            self.remaining -= 1;
            for (s, wet) in pair.iter_mut().zip(self.held) {
                *s = *s * (1. - self.lofi_mix) + wet * self.lofi_mix;
            }
        }
        self.flanger.process(&mut pair);
        self.echo.process(&mut pair);
        pair = self.room.apply(pair);
        pair.map(|s| s * self.fader * brake_gain)
    }
}
struct Fade {
    incoming: usize,
    at: f64,
    cue: f64,
    frames: usize,
    elapsed: usize,
}
pub struct Mixer {
    pub decks: [Voice; 2],
    pub cross: f32,
    pub manual: bool,
    pub pads: [Voice; 9],
    fade: Option<Fade>,
}
impl Default for Mixer {
    fn default() -> Self {
        Self {
            decks: Default::default(),
            pads: Default::default(),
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
        self.fade = None;
    }
    pub fn schedule(&mut self, t: Transition) -> Result<(), ApiError> {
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
        self.fade = Some(Fade {
            incoming,
            at: at.round(),
            cue,
            frames: frames.min(remaining).max(1),
            elapsed: 0,
        });
        Ok(())
    }
    fn advance(&mut self) {
        let Some(f) = self.fade.as_mut() else { return };
        let incoming = f.incoming;
        let from = 1 - incoming;
        if self.decks[from].pos < f.at && self.decks[from].playing {
            return;
        }
        if f.elapsed == 0 {
            self.decks[incoming].seek(f.cue);
            self.decks[incoming].playing = true;
        }
        f.elapsed += 1;
        let sign = if incoming == 1 { 1. } else { -1. };
        self.cross = sign * (2. * f.elapsed as f32 / f.frames as f32 - 1.);
        if f.elapsed == f.frames {
            self.decks[from].pause();
            self.fade = None;
        }
    }
    pub fn render(&mut self, buf: &mut [f32]) {
        let gains = self.decks.each_ref().map(Voice::gains);
        for pair in buf.as_chunks_mut::<2>().0 {
            self.advance();
            let phase = (self.cross + 1.) * 0.5 * FRAC_PI_2;
            let a = self.decks[0].filtered(gains[0]);
            let b = self.decks[1].filtered(gains[1]);
            let mut mixed =
                std::array::from_fn::<_, 2, _>(|i| a[i] * phase.cos() + b[i] * phase.sin());
            for pad in &mut self.pads {
                if pad.playing {
                    let sample = pad.frame();
                    for i in 0..2 {
                        mixed[i] += sample[i] * 0.7;
                    }
                }
            }
            *pair = mixed.map(|v| v.clamp(-1., 1.));
        }
    }
    pub fn live(&self) -> bool {
        self.decks.iter().any(|d| d.playing)
    }
}
pub fn preview_block(voice: &mut Voice, buf: &mut [f32]) {
    for pair in buf.as_chunks_mut::<2>().0 {
        *pair = voice.frame();
    }
}
