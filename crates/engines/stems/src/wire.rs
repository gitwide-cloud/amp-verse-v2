use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Serialize, TS, Default, Clone)]
pub struct Progress {
    pub running: bool,
    pub cancelled: bool,
    pub total: usize,
    pub completed: usize,
    pub failed: usize,
    pub song: Option<String>,
}
#[derive(Serialize, TS)]
pub struct Cache {
    pub size: u64,
    pub cap: u64,
    pub quality: String,
}
#[derive(Deserialize, TS)]
pub struct Prepare {
    pub song_ids: Vec<String>,
}
#[derive(Deserialize, TS)]
pub struct Playlist {
    pub playlist_id: String,
}
#[derive(Deserialize, TS)]
pub struct Cap {
    pub gb: f64,
}
#[derive(Deserialize, TS)]
pub struct Quality {
    #[ts(type = " 'compact' | 'standard' | 'high' ")]
    pub quality: String,
}
