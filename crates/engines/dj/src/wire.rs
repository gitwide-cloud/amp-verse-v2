use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Copy, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Deck {
    A,
    B,
}
#[derive(Deserialize, TS)]
pub struct Load {
    pub deck: Deck,
    pub song: String,
}
#[derive(Deserialize, TS)]
pub struct SelectDeck {
    pub deck: Deck,
}
#[derive(Deserialize, TS)]
pub struct Cue {
    pub deck: Deck,
    pub index: u16,
}
#[derive(Deserialize, TS)]
pub struct Brake {
    pub deck: Deck,
    pub duration_ms: u32,
}
#[derive(Deserialize, TS)]
pub struct Tempo {
    pub deck: Deck,
    pub rate: f64,
}
#[derive(Deserialize, TS)]
pub struct KeyLock {
    pub deck: Deck,
    pub on: bool,
}
#[derive(Deserialize, TS)]
pub struct Eq {
    pub deck: Deck,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}
#[derive(Deserialize, TS)]
pub struct Fader {
    pub deck: Deck,
    pub value: f32,
}
#[derive(Deserialize, TS)]
pub struct Crossfader {
    pub value: f32,
}
#[derive(Deserialize, TS)]
pub struct Preview {
    pub song: String,
}
#[derive(Deserialize, TS)]
pub struct Device {
    pub device_id: String,
}
#[derive(Deserialize, TS)]
pub struct Auto {
    pub on: bool,
}
#[derive(Deserialize, TS)]
pub struct Transition {
    pub deck: Deck,
    pub at_seconds: f64,
    pub duration: f64,
    pub cue_seconds: f64,
}
#[derive(Deserialize, TS)]
pub struct Pad {
    pub pad: usize,
}
#[derive(Deserialize, TS)]
pub struct Sample {
    pub pad: usize,
    pub song: String,
}
#[derive(Deserialize, TS)]
pub struct Filter {
    pub deck: Deck,
    pub hz: f32,
}
#[derive(Deserialize, TS)]
pub struct Flanger {
    pub deck: Deck,
    pub rate_hz: f32,
    pub depth_ms: f32,
    pub mix: f32,
}
#[derive(Deserialize, TS)]
pub struct Reverb {
    pub deck: Deck,
    pub decay_ms: u32,
    pub mix: f32,
}
#[derive(Deserialize, TS)]
pub struct Echo {
    pub deck: Deck,
    pub delay_ms: u32,
    pub feedback: f32,
    pub mix: f32,
}
#[derive(Deserialize, TS)]
pub struct LoFi {
    pub deck: Deck,
    pub bits: u8,
    pub hold_frames: u8,
    pub mix: f32,
}
#[derive(Deserialize, TS)]
pub struct Robot {
    pub deck: Deck,
    pub hz: u32,
    pub mix: f32,
}
#[derive(Serialize, TS)]
pub struct DeckState {
    pub song: Option<String>,
    pub playing: bool,
    pub brake_remaining_ms: u32,
    pub seconds: f64,
    pub duration: f64,
    pub bpm: Option<f64>,
    pub rate: f64,
    pub key_lock: bool,
    pub eq: [f32; 3],
    pub fader: f32,
    pub filter_hz: f32,
    pub robot_hz: u32,
    pub robot_mix: f32,
    pub flanger_rate_hz: f32,
    pub flanger_depth_ms: f32,
    pub flanger_mix: f32,
    pub reverb_decay_ms: u32,
    pub reverb_mix: f32,
    pub echo_delay_ms: u32,
    pub echo_feedback: f32,
    pub echo_mix: f32,
    pub lofi_bits: u8,
    pub lofi_hold_frames: u8,
    pub lofi_mix: f32,
}
#[derive(Serialize, TS)]
pub struct State {
    pub a: DeckState,
    pub b: DeckState,
    pub manual: bool,
    pub crossfader: f32,
    pub scheduled: bool,
    pub transitioning: bool,
}
