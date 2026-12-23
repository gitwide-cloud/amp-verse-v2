pub use amp_library_data::smart_filters::Filter;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Deserialize, Serialize, TS)]
pub struct List {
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
pub struct Play {
    pub id: String,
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
    pub id: String,
    pub name: String,
    pub smart: bool,
    pub folder: String,
}
#[derive(Deserialize, Serialize, TS)]
pub struct Details {
    pub total: usize,
    pub playlist: Summary,
    pub song_ids: Vec<String>,
    pub filters: Vec<Filter>,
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
