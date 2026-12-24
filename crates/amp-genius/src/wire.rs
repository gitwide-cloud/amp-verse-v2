use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
#[derive(Deserialize, TS)]
pub struct Analyze {
    pub ids: Vec<String>,
    pub priority: Priority,
}
#[derive(Deserialize, Serialize, TS, Copy, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Deck,
    Playlist,
    Recent,
    Normal,
}
#[derive(Deserialize, TS)]
pub struct Need {
    pub ids: Vec<String>,
    pub within_s: u32,
}
#[derive(Deserialize, TS)]
pub struct SongId {
    pub id: String,
}
#[derive(Deserialize, TS)]
pub struct SetKey {
    pub id: String,
    pub key: String,
}
#[derive(Deserialize, TS)]
pub struct SetGrid {
    pub id: String,
    #[ts(type = "Record<string, unknown>")]
    pub grid: Value,
}
#[derive(Deserialize, TS)]
pub struct SetTags {
    pub id: String,
    #[ts(type = "Record<string, unknown>")]
    pub tags: Value,
}
#[derive(Deserialize, TS)]
pub struct Accept {
    pub id: String,
    #[ts(type = "string | Record<string, unknown>")]
    pub candidate: Value,
}
#[derive(Deserialize, TS)]
pub struct Feedback {
    pub id: String,
    pub kind: String,
    #[ts(type = "unknown")]
    pub before: Value,
    #[ts(type = "unknown")]
    pub after: Value,
    #[ts(type = "unknown")]
    pub features: Value,
}
#[derive(Deserialize, TS)]
pub struct Recheck {
    #[ts(type = "Record<string, unknown>")]
    pub filter: Value,
}
#[derive(Deserialize, TS)]
pub struct Setup {
    pub online: bool,
    #[ts(optional)]
    pub key: Option<String>,
    #[ts(optional)]
    pub write_tags: Option<bool>,
    #[ts(optional)]
    pub organize: Option<bool>,
}
#[derive(Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Quick,
    Deep,
    Manual,
    Online,
}
#[derive(Serialize, Deserialize, TS)]
pub struct Field {
    #[ts(type = "unknown")]
    pub value: Value,
    pub confidence: f64,
    pub source: Source,
}
#[derive(Serialize, TS)]
pub struct AnalysisResult(pub std::collections::BTreeMap<String, Field>);
#[derive(Clone, Serialize, TS)]
pub struct Job {
    pub id: String,
    pub priority: Priority,
    pub stage: String,
}
#[derive(Serialize, TS)]
pub struct Stage {
    pub id: String,
    pub stage: String,
}
#[derive(Serialize, TS)]
pub struct NeedsCheck {
    pub id: String,
    pub reason: String,
}
#[derive(Serialize, TS)]
pub struct Relearned {
    pub rule: String,
    pub songs: Vec<String>,
}
#[derive(Serialize, TS)]
pub struct Learning {
    pub corrections: u64,
    pub weights: [f64; 4],
    pub outbox: u64,
}
#[derive(Serialize, TS)]
pub struct SetupStatus {
    pub online: bool,
    pub key: String,
    pub write_tags: bool,
    pub organize: bool,
    pub registration_url: String,
    pub first_run: bool,
}
