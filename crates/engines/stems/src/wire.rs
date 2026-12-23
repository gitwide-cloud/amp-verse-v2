use serde::Serialize;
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
