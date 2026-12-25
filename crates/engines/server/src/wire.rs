use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
#[derive(Deserialize, TS)]
pub struct ControlCommand {
    pub password: String,
    pub engine: String,
    pub method: String,
    pub params: Value,
}
#[derive(Deserialize, TS)]
pub struct PairFinish {
    pub code: String,
    pub device_key: String,
}
#[derive(Serialize, Deserialize, Clone, TS)]
pub struct Peer {
    #[ts(type = "string")]
    pub address: std::net::SocketAddr,
    pub certificate: String,
    pub device: String,
}
#[derive(Deserialize, TS)]
pub struct Connect {
    #[ts(type = "string")]
    pub address: std::net::SocketAddr,
    pub certificate: String,
    pub code: String,
}
#[derive(Serialize, TS)]
pub struct Invite {
    pub link: Option<String>,
    pub code: String,
    pub certificate: String,
    pub fingerprint: String,
    pub address: String,
    pub qr_svg: String,
}
#[derive(Deserialize, TS)]
pub struct DeviceId {
    pub device: String,
}
#[derive(Deserialize, TS)]
pub struct Sync {
    #[ts(optional)]
    pub catalog_digest: Option<String>,
    pub since: u64,
    #[ts(optional)]
    pub catalog_offset: Option<usize>,
    #[ts(optional)]
    pub catalog_revision: Option<String>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct CatalogTrack {
    #[serde(default)]
    pub skip: bool,
    pub id: String,
    pub title: String,
    pub artist: Option<String>,
    pub size: u64,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub energy: Option<f64>,
}
#[derive(Deserialize, Serialize, TS)]
pub struct CatalogPage {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reused_digest: Option<String>,
    pub revision: String,
    pub total: usize,
    pub songs: Vec<CatalogTrack>,
    #[serde(default)]
    pub next_offset: Option<usize>,
}
#[derive(Deserialize, TS)]
pub struct Restore {
    pub backup: String,
}
#[derive(Deserialize, TS)]
pub struct Log {
    pub limit: u32,
}
#[derive(Deserialize, TS)]
pub struct Remote {
    pub mode: String,
    #[ts(type = "Record<string, unknown>")]
    pub settings: Value,
}
#[derive(Deserialize, TS)]
pub struct Admin {
    pub password: String,
}
#[derive(Serialize, Deserialize, Clone, Default, TS)]
pub struct Connection {
    pub time: u64,
    pub peer: String,
    pub allowed: bool,
    pub operation: String,
}
#[derive(Serialize, TS)]
pub struct Device {
    pub id: String,
    pub paired_at: u64,
    pub last_sync: u64,
    pub revoked: bool,
    pub name: String,
    pub role: String,
    pub last_seen: u64,
    pub media_access: bool,
}
#[derive(Serialize, TS)]
pub struct Backup {
    pub backup: String,
    pub created: u64,
    pub bytes: u64,
}
#[derive(Deserialize, TS)]
pub struct Grant {
    pub device: String,
    pub on: bool,
}
#[derive(Deserialize, TS)]
pub struct AcceptCommands {
    pub on: bool,
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UploadSong {
    pub id: String,
}
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UploadPage {
    #[ts(optional)]
    pub offset: Option<u32>,
    #[ts(optional)]
    pub limit: Option<u32>,
}
#[derive(Serialize, TS)]
pub struct UploadedSong {
    pub id: String,
    pub song_id: String,
    pub title: String,
    pub size: u64,
    pub device: String,
    pub name: String,
    pub uploaded_at: u64,
}
#[derive(Serialize, TS)]
pub struct UploadReceipt {
    pub id: String,
    pub song_id: String,
    pub analysis_queued: bool,
}
