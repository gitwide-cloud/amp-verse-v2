pub use crate::feed::Episode;
#[derive(Clone, Copy, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum AdMode {
    #[default]
    Default,
    On,
    Off,
}
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct GlobalSettings {
    #[ts(optional)]
    pub skip_ads: Option<bool>,
}
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ShowSettings {
    pub id: String,
    #[ts(optional)]
    pub skip_ads: Option<AdMode>,
}
#[derive(Clone, Debug, Serialize, Deserialize, TS)]
pub struct AdSegment {
    pub start: f64,
    pub end: f64,
    pub source: String,
    pub confidence: f64,
}
use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Deserialize, TS)]
pub struct Search {
    pub query: String,
}
#[derive(Clone, Serialize, Deserialize, TS)]
pub struct Found {
    pub title: String,
    pub author: String,
    pub artwork: String,
    pub feed_url: String,
    pub url: String,
}
#[derive(Deserialize, TS)]
pub struct Subscribe {
    pub url: String,
}
#[derive(Deserialize, TS)]
pub struct Channel {
    pub id: String,
}
#[derive(Deserialize, TS)]
pub struct List {
    #[ts(optional)]
    pub query: Option<String>,
}
#[derive(Deserialize, TS)]
pub struct Episodes {
    pub id: String,
    #[ts(optional)]
    pub query: Option<String>,
}
#[derive(Deserialize, TS)]
pub struct Refresh {
    #[ts(optional)]
    pub id: Option<String>,
}
#[derive(Deserialize, TS)]
pub struct SelectEpisode {
    pub episode: String,
}
#[derive(Deserialize, TS)]
pub struct Progress {
    pub episode: String,
    pub seconds: f64,
}
#[derive(Serialize, TS)]
pub struct Subscription {
    pub id: String,
    pub url: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub categories: Vec<String>,
    pub artwork: String,
    pub count: usize,
}
#[derive(Serialize, TS)]
pub struct Item {
    pub episode: Episode,
    pub seconds: f64,
    pub downloaded: bool,
    pub saved: bool,
    pub note: String,
}
#[derive(Serialize, TS)]
pub struct Download {
    pub episode: String,
    pub bytes: u64,
    pub total: Option<u64>,
}
#[derive(Serialize, TS)]
pub struct Changed {
    pub ids: Vec<String>,
}
