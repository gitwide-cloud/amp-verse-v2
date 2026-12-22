//! Lab effects for offline renders and live 48 kHz stereo decks.
mod tune;
pub use tune::AutoTune;
mod room;
pub use room::Room;
use std::f32::consts::TAU;
const RATE: f64 = 48000.;
#[derive(Default)]
pub struct Sweep {
    frames: Vec<[f32; 2]>,
    pos: usize,
    phase: f64,
    pub rate: f32,
    pub depth: f32,
    pub mix: f32,
}
impl Sweep {
    pub fn clear(&mut self) {
        self.frames.fill([0.; 2]);
        self.pos = 0;
        self.phase = 0.;
    }
    pub fn process(&mut self, pair: &mut [f32; 2]) {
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
impl Sweep {
    pub fn configure(&mut self, rate_hz: f32, depth_ms: f32, mix: f32) -> Result<(), &'static str> {
        if !(0.05..=5.).contains(&rate_hz)
            || !(0.0..=9.).contains(&depth_ms)
            || !(0.0..=1.).contains(&mix)
        {
            return Err("Invalid effect settings.");
        }
        let f = self;
        if mix == 0. {
            f.clear();
        } else {
            // Maximum 10 ms delay plus one interpolation frame.
            f.frames.resize(RATE as usize / 100 + 1, [0.; 2]);
        }
        f.rate = rate_hz;
        f.depth = depth_ms;
        f.mix = mix;
        Ok(())
    }
}
pub struct Color {
    pub robot_hz: u32,
    pub robot_mix: f32,
    robot_phase: u32,
    pub lofi_bits: u8,
    pub lofi_hold: u8,
    pub lofi_mix: f32,
    remaining: u8,
    held: [f32; 2],
}
impl Default for Color {
    fn default() -> Self {
        Self {
            robot_hz: 100,
            robot_mix: 0.,
            robot_phase: 0,
            lofi_bits: 8,
            lofi_hold: 3,
            lofi_mix: 0.,
            remaining: 0,
            held: [0.; 2],
        }
    }
}
impl Color {
    pub fn clear(&mut self) {
        self.robot_phase = 0;
        self.remaining = 0;
    }
    pub fn set_robot(&mut self, hz: u32, mix: f32) -> Result<(), &'static str> {
        if !(20..=2000).contains(&hz) || !(0.0..=1.).contains(&mix) {
            return Err("Invalid robot settings.");
        }
        self.robot_hz = hz;
        self.robot_mix = mix;
        Ok(())
    }
    pub fn set_lofi(&mut self, bits: u8, hold_frames: u8, mix: f32) -> Result<(), &'static str> {
        if !(2..=16).contains(&bits)
            || !(1..=48).contains(&hold_frames)
            || !(0.0..=1.).contains(&mix)
        {
            return Err("Invalid lo-fi settings.");
        }
        self.lofi_bits = bits;
        self.lofi_hold = hold_frames;
        self.lofi_mix = mix;
        self.remaining = 0;
        Ok(())
    }

    pub fn apply(&mut self, mut pair: [f32; 2]) -> [f32; 2] {
        let mut gain = 1.;
        if self.robot_mix > 0. {
            // Advance once per output frame, independent of the source playback rate.
            let carrier = (TAU * self.robot_phase as f32 / RATE as f32).cos();
            self.robot_phase = (self.robot_phase + self.robot_hz) % RATE as u32;
            gain *= 1. - self.robot_mix + self.robot_mix * carrier;
        }
        pair = pair.map(|v| v * gain);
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
        pair
    }
}

impl Sweep {
    pub fn new() -> Self {
        Self {
            rate: 0.5,
            depth: 4.,
            ..Default::default()
        }
    }
}

use amp_filter_api::{Change, Processor, Settings};
struct DeckFilters {
    color: Color,
    tune: AutoTune,
    flanger: Sweep,
    room: Room,
}
pub fn deck_filters() -> Box<dyn Processor> {
    Box::new(DeckFilters {
        color: Color::default(),
        tune: AutoTune::default(),
        flanger: Sweep::new(),
        room: Room::default(),
    })
}
impl Processor for DeckFilters {
    fn configure(&mut self, change: Change<'_>) -> Result<(), &'static str> {
        match change {
            Change::Tune(key, strength) => self.tune.configure(key, strength),
            Change::Robot(hz, mix) => self.color.set_robot(hz, mix),
            Change::LoFi(bits, hold, mix) => self.color.set_lofi(bits, hold, mix),
            Change::Flanger(rate, depth, mix) => self.flanger.configure(rate, depth, mix),
            Change::Reverb(decay, mix) => self.room.configure(decay, mix),
        }
    }
    fn settings(&self) -> Settings {
        Settings {
            auto_tune_strength: self.tune.strength,
            robot_hz: self.color.robot_hz,
            robot_mix: self.color.robot_mix,
            flanger_rate_hz: self.flanger.rate,
            flanger_depth_ms: self.flanger.depth,
            flanger_mix: self.flanger.mix,
            reverb_decay_ms: self.room.decay_ms(),
            reverb_mix: self.room.mix(),
            lofi_bits: self.color.lofi_bits,
            lofi_hold_frames: self.color.lofi_hold,
            lofi_mix: self.color.lofi_mix,
        }
    }
    fn clear(&mut self) {
        self.color.clear();
        self.tune.clear();
        self.flanger.clear();
        self.room.clear();
    }
    fn before_echo(&mut self, pair: [f32; 2]) -> [f32; 2] {
        let mut pair = self.color.apply(self.tune.apply(pair));
        self.flanger.process(&mut pair);
        pair
    }
    fn after_echo(&mut self, pair: [f32; 2]) -> [f32; 2] {
        self.room.apply(pair)
    }
}
