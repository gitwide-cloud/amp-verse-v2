use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Deserialize, TS)]
pub struct Start {
    pub playlist_id: String,
    pub energy_style: String,
    #[ts(optional)]
    pub mood_skips: Option<Vec<String>>,
    #[ts(optional)]
    pub source_type: Option<String>,
    #[ts(optional)]
    pub as_profile: Option<String>,
    #[ts(optional)]
    pub prepare_only: Option<bool>,
}
#[derive(Deserialize, TS)]
pub struct AddRequest {
    pub song: String,
    pub from: String,
    #[ts(optional)]
    pub id: Option<String>,
}
#[derive(Clone, Deserialize, Serialize, PartialEq, Debug, TS)]
pub struct SongRequest {
    pub id: String,
    pub song: String,
    pub from: String,
}
#[derive(Deserialize, TS)]
pub struct SelectRequest {
    pub request: String,
}
#[derive(Deserialize, TS)]
pub struct Block {
    pub guest: String,
}
#[derive(Serialize, Deserialize, Clone, TS)]
pub struct Transition {
    #[ts(optional)]
    pub deck: Option<String>,
    #[ts(optional)]
    pub handoff: Option<String>,
    pub song: String,
    pub request: Option<String>,
    pub at_seconds: f64,
    pub duration: f64,
    pub cue_seconds: f64,
    pub safe_mode: bool,
}
#[derive(Serialize, TS)]
pub struct Plan {
    pub running: bool,
    pub manual: bool,
    pub safe_mode: bool,
    pub current: Option<String>,
    pub next: Vec<Transition>,
    /// Issue 360 Hold: DJ⚡Ai stays on this song until released.
    pub hold: bool,
    pub ready: bool,
}
