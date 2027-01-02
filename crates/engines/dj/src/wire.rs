use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Copy, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Deck {
    A,
    B,
}
#[derive(Deserialize, TS)]
pub struct LoadStems {
    pub deck: Deck,
    pub song: String,
    #[ts(optional)]
    pub vocals: Option<String>,
    #[ts(optional)]
    pub drums: Option<String>,
    #[ts(optional)]
    pub prepared: Option<bool>,
}
#[derive(Deserialize, TS)]
pub struct StemGains {
    pub deck: Deck,
    pub vocals: f32,
    pub backing: f32,
    #[ts(optional)]
    pub drums: Option<f32>,
    #[ts(optional)]
    pub bass: Option<f32>,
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
/// Issue 360 Loops tab: loop 1, 2, 4, 8 or 16 beats from where deck A or B is now; 0 ends it.
#[derive(Deserialize, TS)]
pub struct DeckLoop {
    pub deck: Deck,
    pub beats: u8,
}
/// Issue 360 Jump tab: move deck A or B by this many beats, back when negative (at most 64).
#[derive(Deserialize, TS)]
pub struct DeckJump {
    pub deck: Deck,
    pub beats: i8,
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
    /// Filter shape over the blend (issue 360 Filter block). Off by default.
    #[serde(default)]
    pub filter: TransitionFilter,
}
#[derive(Deserialize, TS, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TransitionFilter {
    #[default]
    Off,
    /// The outgoing deck closes to a low-pass.
    LowPass,
    /// The outgoing deck thins out to a high-pass.
    HighPass,
    /// Outgoing high-pass rises while the incoming low-pass opens.
    Sweep,
    /// The outgoing deck leaves on an echo.
    EchoOut,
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
#[serde(untagged)]
#[serde(deny_unknown_fields)]
pub enum Filter {
    Cutoff { deck: Deck, hz: f32 },
    Sweep { deck: Deck, filter: f32 },
}
#[derive(Deserialize, TS)]
pub struct AutoTune {
    pub deck: Deck,
    pub strength: f32,
}
pub const BASIC_FILTERS: [&str; 4] = ["set_eq", "set_filter", "set_echo", "brake"];
pub const FILTERS: [&str; 9] = [
    "set_eq",
    "set_filter",
    "set_auto_tune",
    "set_robot",
    "set_lofi",
    "set_flanger",
    "set_echo",
    "set_reverb",
    "brake",
];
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
    pub stem_gains: Vec<f32>,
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
    pub filter_high_pass: bool,
    pub auto_tune_strength: f32,
    pub auto_tune_key: Option<String>,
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
    /// Issue 360 meters: loudness after the channel fader, 0 to 1.
    pub level: f32,
    pub reconnecting: bool,
    pub buffering: bool,
}
/// Pro decks 3 to 6 (issue 360). They play into the mix after the crossfader, each with its own
/// fader; DJ⚡Ai never touches them. Move one into deck A or B to have it mixed.
#[derive(Deserialize, TS)]
pub struct SideSlot {
    pub slot: u8,
}
#[derive(Deserialize, TS)]
pub struct SideLoad {
    pub slot: u8,
    pub song: String,
}
#[derive(Deserialize, TS)]
pub struct SideCue {
    pub slot: u8,
    pub index: u16,
}
#[derive(Deserialize, TS)]
pub struct SideFader {
    pub slot: u8,
    pub value: f32,
}
#[derive(Deserialize, TS)]
pub struct SideLoop {
    pub slot: u8,
    /// 0 clears the loop; otherwise 1, 2, 4, 8 or 16 beats from where the deck is now.
    pub beats: u8,
}
#[derive(Deserialize, TS)]
pub struct SideMove {
    pub slot: u8,
    pub to: Deck,
}
#[derive(Serialize, TS)]
pub struct SideState {
    pub slot: u8,
    pub deck: DeckState,
    /// Loop length in beats, or 0 when not looping.
    pub loop_beats: u8,
}
#[derive(Serialize, TS)]
pub struct State {
    pub a: DeckState,
    pub b: DeckState,
    pub side: Vec<SideState>,
    /// Loop length on decks A and B in beats, 0 when not looping.
    pub loops: [u8; 2],
    pub manual: bool,
    pub crossfader: f32,
    pub scheduled: bool,
    pub transitioning: bool,
}
