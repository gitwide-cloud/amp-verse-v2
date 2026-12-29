use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

#[derive(Default, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CircleShare {
    pub lists: bool,
    pub tags: bool,
    pub analysis: bool,
    pub notes: bool,
    pub skins: bool,
    pub addons: bool,
}
#[derive(Serialize, TS)]
pub struct CircleMember {
    pub id: String,
    pub name: String,
    pub online: bool,
    pub me: bool,
}
#[derive(Serialize, TS)]
pub struct Circle {
    pub id: String,
    pub name: String,
    pub members: Vec<CircleMember>,
    pub transport: String,
    pub last_sync: Option<u64>,
    pub share: CircleShare,
}
#[derive(Serialize, TS)]
pub struct CircleFeedItem {
    pub item: String,
    pub kind: String,
    pub title: String,
    pub from: String,
    pub at: u64,
    pub entries: u32,
}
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
    /// Optional normalized Genius descriptor, compact enough for catalog paging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub sonic: Option<[u8; 12]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub track_number: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(type = "[number, number, string, string][]")]
    pub dj_pads: Vec<(u16, f64, String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub analysis_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub year: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub album_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub grouping: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub analysis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub rating: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub rating_source: Option<String>,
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

// Local administration and catalog contracts. A partner cannot provide its
// own grant or impersonate an inviter by passing any of these structures.
#[derive(Serialize, Deserialize, TS)]
pub struct SyncWindow {
    pub start: String,
    pub end: String,
}
#[derive(Serialize, Deserialize, TS)]
pub struct SyncSettings {
    #[ts(type = "\"off\" | \"playlists\" | \"all\"")]
    pub mode: String,
    pub playlists: Vec<String>,
    pub folders: Vec<String>,
    pub every_days: u8,
    pub window: SyncWindow,
    pub max_mbps: Option<u32>,
    pub disk_limit_gb: u32,
}
#[derive(Serialize, Deserialize, TS)]
pub struct PartnerLimits {
    pub max_mbps: Option<u32>,
    pub disk_limit_gb: Option<u32>,
    pub window: Option<SyncWindow>,
}
#[derive(Serialize, Deserialize, TS)]
pub struct PartnerStats {
    pub songs_copied: u64,
    pub bytes_copied: u64,
    pub last_run: Option<u64>,
    pub next_run: Option<u64>,
}
#[derive(Serialize, Deserialize, TS)]
pub struct Partner {
    pub share: PartnerShare,
    pub id: String,
    pub name: String,
    pub address: String,
    #[ts(type = "\"direct\" | \"tailscale\"")]
    pub mode: String,
    pub online: bool,
    pub last_seen: u64,
    pub sync: SyncSettings,
    #[ts(type = "\"on\" | \"paused\"")]
    pub sharing: String,
    #[serde(default)]
    pub receive_playlists: bool,
    pub stats: PartnerStats,
    pub fingerprint: String,
    pub version: String,
    pub public_songs: u64,
    pub public_bytes: u64,
    pub limits: PartnerLimits,
    pub revoked: bool,
}
#[derive(Serialize, Deserialize, TS)]
pub struct PartnerInvite {
    pub address: String,
    pub code: String,
    pub certificate: String,
    pub fingerprint: String,
    pub qr_svg: String,
    pub text: String,
    pub expires_at: u64,
}
#[derive(Serialize, Deserialize, TS)]
#[serde(untagged)]
pub enum PartnerConnect {
    Text {
        text: String,
    },
    Fields {
        address: String,
        certificate: String,
        code: String,
        #[ts(optional)]
        name: Option<String>,
    },
}
#[derive(Serialize, Deserialize, TS)]
pub struct PartnerSet {
    #[ts(optional)]
    pub share: Option<PartnerShare>,
    pub id: String,
    #[ts(optional)]
    pub name: Option<String>,
    #[ts(optional, type = "\"on\" | \"paused\"")]
    pub sharing: Option<String>,
    #[ts(optional)]
    pub sync: Option<SyncSettings>,
    #[ts(optional)]
    pub receive_playlists: Option<bool>,
    #[ts(optional=nullable)]
    pub tailscale: Option<String>,
}
#[derive(Serialize, Deserialize, TS)]
pub struct PartnerPlaylist {
    pub id: String,
    pub name: String,
    #[ts(type = "\"playlist\" | \"smart\" | \"crate\"")]
    pub kind: String,
    pub songs: u64,
    pub bytes: u64,
}
#[derive(Serialize, Deserialize, TS)]
pub struct PartnerFolder {
    pub id: String,
    pub name: String,
    pub songs: u64,
    pub bytes: u64,
}
#[derive(Serialize, Deserialize, TS)]
pub struct PartnerCatalog {
    pub id: String,
    pub offset: u64,
    pub limit: u16,
    #[ts(optional)]
    pub query: Option<String>,
}
#[derive(Serialize, Deserialize, TS)]
pub struct PartnerPage {
    #[ts(
        type = "Array<({id:string, title:string, artist:string|null, access:'request'} | Omit<import('./library').SongRow, 'path'>) & {have:'same'|'other_version'|'no'}>"
    )]
    pub songs: Vec<Value>,
    pub total: u64,
    pub seq: u64,
}
#[derive(Serialize, Deserialize, TS)]
pub struct AccessSong {
    pub id: String,
    pub title: String,
    pub artist: String,
}
#[derive(Serialize, Deserialize, TS)]
pub struct AccessRequest {
    pub request: String,
    pub partner: String,
    pub partner_name: String,
    pub songs: Vec<AccessSong>,
    pub at: u64,
}
#[derive(Serialize, Deserialize, TS)]
pub struct AccessAsk {
    pub id: String,
    pub songs: Vec<String>,
}
#[derive(Serialize, Deserialize, TS)]
pub struct AccessAnswer {
    pub request: String,
    #[ts(type = "\"once\" | \"always\" | \"no\"")]
    pub allow: String,
}
#[derive(Clone, Serialize, Deserialize, TS)]
pub struct JobSource {
    pub partner: String,
    pub name: String,
    pub bytes: u64,
}
#[derive(Clone, Serialize, Deserialize, TS)]
pub struct TransferJob {
    pub job: u32,
    #[ts(type = "\"copy\" | \"mirror\"")]
    pub kind: String,
    pub from: String,
    pub to: String,
    pub title: String,
    #[ts(
        type = "\"queued\" | \"running\" | \"paused\" | \"waiting_window\" | \"verifying\" | \"done\" | \"failed\" | \"cancelled\""
    )]
    pub state: String,
    pub songs_done: usize,
    pub songs_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub rate_bps: u64,
    pub eta_s: Option<u64>,
    pub sources: Vec<JobSource>,
    pub message: Option<String>,
    pub started_at: u64,
    pub updated_at: u64,
}
#[derive(Serialize, Deserialize, TS)]
pub struct CopyEstimate {
    pub songs: usize,
    pub bytes: u64,
    pub already_have: usize,
    pub other_version: usize,
    pub free_bytes: u64,
    pub fits: bool,
}
#[derive(Serialize, Deserialize, TS)]
pub struct CopySelection {
    pub from: String,
    #[ts(optional)]
    pub playlists: Option<Vec<String>>,
    #[ts(optional)]
    pub songs: Option<Vec<String>>,
    #[ts(optional)]
    pub folders: Option<Vec<String>>,
    #[ts(optional, type = "\"now\" | \"window\"")]
    pub schedule: Option<String>,
}
#[derive(Serialize, Deserialize, TS)]
pub struct JobControl {
    pub job: u32,
    #[ts(type = "\"pause\" | \"resume\" | \"cancel\"")]
    pub action: String,
}
#[derive(Serialize, Deserialize, TS)]
pub struct PartnerShare {
    pub analysis: bool,
    pub learn_from: bool,
}
