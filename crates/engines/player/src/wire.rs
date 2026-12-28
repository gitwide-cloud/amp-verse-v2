use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Deserialize, TS)]
pub struct Play {
    #[ts(optional)]
    pub song: Option<String>,
    #[ts(optional)]
    pub queue_index: Option<usize>,
}
#[derive(Clone, Deserialize, TS)]
pub struct SkipSegment {
    pub start: f64,
    pub end: f64,
    pub confidence: f64,
}
#[derive(Deserialize, TS)]
pub struct SkipSegments {
    #[ts(optional)]
    pub episode: Option<String>,
    pub segments: Vec<SkipSegment>,
}
#[derive(Clone, Serialize, Deserialize, TS)]
pub struct PlayEpisode {
    pub episode: String,
    pub path: String,
    pub seconds: f64,
}
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetStem {
    pub part: StemPart,
}
#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
pub enum StemPart {
    #[default]
    Original,
    Vocals,
    Instrumental,
}
#[derive(Deserialize, TS)]
pub struct Seconds {
    pub seconds: f64,
}
#[derive(Deserialize, TS)]
pub struct SetQueue {
    #[ts(optional)]
    pub source: Option<String>,
    pub ids: Vec<String>,
    pub start: usize,
}
#[derive(Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    Next,
    End,
}
#[derive(Deserialize, TS)]
pub struct Enqueue {
    pub ids: Vec<String>,
    pub position: Placement,
}
#[derive(Deserialize, TS)]
pub struct Remove {
    pub queue_index: usize,
}
#[derive(Deserialize, TS)]
pub struct Move {
    pub from: usize,
    pub to: usize,
}
#[derive(Deserialize, TS)]
pub struct Volume {
    pub volume: f32,
}
#[derive(Deserialize, TS)]
pub struct OutputDevice {
    pub device_id: String,
}
#[derive(Deserialize, TS)]
pub struct Loudness {
    pub on: bool,
    pub target_lufs: f64,
}
#[derive(Default, Clone, Copy, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Playing,
    Paused,
    #[default]
    Stopped,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}
#[derive(Deserialize, TS)]
pub struct SetShuffle {
    pub on: bool,
}
#[derive(Deserialize, TS)]
pub struct SetRepeat {
    pub mode: Repeat,
}
#[derive(Serialize, TS)]
pub struct State {
    pub shuffle: bool,
    pub repeat: Repeat,
    pub repeat_all_available: bool,
    pub state: Status,
    pub part: StemPart,
    pub song: Option<String>,
    pub queue_index: Option<usize>,
}
#[derive(Serialize, TS)]
pub struct Position {
    pub seconds: f64,
    pub duration: f64,
}
#[derive(Serialize, TS)]
pub struct Queue {
    pub ids: Vec<String>,
    pub start: Option<usize>,
}
#[derive(Serialize, Deserialize, Clone, TS)]
#[serde(default)]
pub struct Settings {
    pub shuffle: bool,
    pub repeat: Repeat,
    pub volume: f32,
    pub device_id: String,
    pub crossfade: f64,
    pub on: bool,
    pub target_lufs: f64,
    pub low_bandwidth: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            shuffle: false,
            repeat: Repeat::Off,
            volume: 1.,
            device_id: "default".into(),
            crossfade: 8.,
            on: false,
            target_lufs: -14.,
            low_bandwidth: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackOwner {
    Music,
    Bookshelf,
    Podcasts,
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Restore {
    pub owner: PlaybackOwner,
    #[ts(optional)]
    pub id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, TS)]
pub struct PlaybackMemory {
    pub owner: PlaybackOwner,
    pub id: String,
    pub seconds: f64,
    pub ids: Vec<String>,
    pub queue_index: Option<usize>,
    pub list_id: Option<String>,
    pub smart: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
}
