pub use amp_library_data::smart_filters::Filter;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Deserialize, Serialize, TS)]
pub struct List {
    #[ts(optional)]
    pub as_profile: Option<String>,
    #[ts(optional)]
    pub folder: Option<String>,
    #[ts(optional)]
    pub query: Option<String>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Create {
    #[ts(optional)]
    pub folder: Option<String>,
    pub name: String,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Get {
    pub id: String,
    #[ts(optional)]
    pub limit: Option<usize>,
    #[ts(optional)]
    pub offset: Option<usize>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Rename {
    pub id: String,
    pub name: String,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Add {
    pub id: String,
    pub song_ids: Vec<String>,
    #[ts(optional)]
    pub position: Option<usize>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct ReplaceSong {
    pub id: String,
    pub position: usize,
    pub song_id: String,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Remove {
    pub id: String,
    pub positions: Vec<usize>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Move {
    pub id: String,
    pub from: usize,
    pub to: usize,
}
#[derive(Deserialize, Serialize, TS)]
pub struct CreateSmart {
    #[ts(optional)]
    pub folder: Option<String>,
    pub name: String,
    pub filters: Vec<Filter>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Preview {
    #[ts(optional)]
    pub folder: Option<String>,
    pub filters: Vec<Filter>,
    pub limit: usize,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Import {
    #[ts(optional)]
    pub folder: Option<String>,
    pub path: String,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Export {
    pub id: String,
    pub format: String,
    pub path: String,
}
#[derive(Deserialize, Serialize, TS)]
pub struct CopyShared {
    pub id: String,
    pub from_profile: String,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Play {
    pub id: String,
    #[ts(optional)]
    pub as_profile: Option<String>,
    #[ts(optional)]
    pub shuffle: Option<bool>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct RecordPlay {
    pub id: String,
    pub song: String,
    pub minute: f64,
    #[ts(optional)]
    pub energy: Option<f64>,
    #[ts(optional)]
    pub skipped: Option<bool>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Summary {
    pub kind: String,
    pub id: String,
    pub name: String,
    pub smart: bool,
    pub folder: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}
#[derive(Default, Deserialize, Serialize, TS)]
#[serde(default)]
pub struct Options {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub energy_style: Option<String>,
    pub shuffle: bool,
    pub repeat: Repeat,
}
#[derive(Deserialize, TS)]
pub struct SetOptions {
    pub id: String,
    #[ts(optional)]
    pub energy_style: Option<String>,
    #[ts(optional)]
    pub shuffle: Option<bool>,
    #[ts(optional)]
    pub repeat: Option<Repeat>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Details {
    #[serde(rename = "crate", skip_serializing_if = "Option::is_none")]
    #[ts(optional, rename = "crate")]
    pub crate_info: Option<CrateInfo>,
    #[serde(default)]
    pub options: Options,
    pub total: usize,
    pub playlist: Summary,
    pub song_ids: Vec<String>,
    pub filters: Vec<Filter>,
}
#[derive(Deserialize, Serialize, TS)]
#[serde(tag = "type")]
pub enum Entry {
    Song { id: String },
    Playlist { id: String },
}
#[derive(Deserialize, Serialize, TS)]
pub enum AutoReset {
    Off,
    WhenFinished,
    NextDay,
}
#[derive(Deserialize, Serialize, TS)]
pub struct CrateInfo {
    pub entries: Vec<Entry>,
    pub played: std::collections::BTreeMap<String, u32>,
    pub play_limit: u32,
    pub auto_reset: AutoReset,
    pub last_reset: Option<i64>,
    pub remaining: usize,
    pub total: usize,
}
#[derive(Deserialize, Serialize, TS)]
pub struct CrateAddPlaylist {
    pub id: String,
    pub playlist_id: String,
    #[ts(optional)]
    pub position: Option<usize>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct CrateSettings {
    pub id: String,
    #[ts(optional)]
    pub play_limit: Option<u32>,
    #[ts(optional)]
    pub auto_reset: Option<AutoReset>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Changed {
    pub id: String,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Members {
    pub song_ids: Vec<String>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Saved {
    pub id: String,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Success {
    pub ok: bool,
}
