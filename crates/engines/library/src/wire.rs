use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
#[derive(Deserialize, TS)]
pub struct SetVisibility {
    #[ts(optional)]
    pub ids: Option<Vec<String>>,
    #[ts(optional)]
    pub folder: Option<String>,
    #[ts(optional)]
    pub playlist: Option<String>,
    #[ts(optional)]
    pub playlists: Option<Vec<String>>,
    pub visibility: Option<Visibility>,
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Public,
    #[default]
    Unlisted,
    Private,
}
#[derive(Serialize, TS)]
pub struct FolderVisibility {
    pub path: String,
    pub visibility: Option<Visibility>,
}
#[derive(Serialize, TS)]
pub struct FolderVisibilities {
    pub folders: Vec<FolderVisibility>,
}
#[derive(Deserialize, TS)]
pub struct SetSkip {
    pub ids: Vec<String>,
    pub skip: bool,
}
#[derive(Deserialize, TS)]
pub struct FolderParams {
    pub path: String,
}
#[derive(Deserialize, TS)]
pub struct Rescan {
    #[ts(optional)]
    pub folder: Option<String>,
}
#[derive(schemars::JsonSchema, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisFilter {
    Review,
    Done,
    Waiting,
    Failed,
}
#[derive(Default, Deserialize, TS)]
pub struct Filters {
    #[ts(optional)]
    pub analysis: Option<AnalysisFilter>,
    #[ts(optional)]
    pub genre: Option<String>,
    #[ts(optional)]
    pub tag: Option<String>,
    #[ts(optional)]
    pub keys: Option<Vec<String>>,
    #[ts(optional)]
    pub bpm_min: Option<f64>,
    #[ts(optional)]
    pub bpm_max: Option<f64>,
    #[ts(optional)]
    pub energy_min: Option<f64>,
    #[ts(optional)]
    pub energy_max: Option<f64>,
}
#[derive(schemars::JsonSchema, Deserialize, TS)]
pub struct Songs {
    #[serde(flatten)]
    #[ts(flatten)]
    #[schemars(skip)]
    pub filters: Filters,
    #[ts(optional)]
    #[schemars(skip)]
    pub device: Option<String>,
    #[ts(optional)]
    #[schemars(skip)]
    pub skip: Option<bool>,
    #[ts(optional)]
    pub query: Option<String>,
    #[ts(optional)]
    pub sort: Option<String>,
    pub offset: usize,
    #[schemars(range(min = 1, max = 1000))]
    pub limit: usize,
}
#[derive(schemars::JsonSchema, Deserialize, TS)]
pub struct SongParams {
    pub id: String,
}
#[derive(schemars::JsonSchema, Deserialize, TS)]
pub struct Artwork {
    pub id: String,
    #[schemars(range(min = 1, max = 1024))]
    pub size: u32,
}
#[derive(Deserialize, TS)]
pub struct SetTags {
    pub id: String,
    #[ts(type = "Tags")]
    pub tags: Value,
    #[ts(optional)]
    pub filename: Option<String>,
}
#[derive(Deserialize, TS)]
pub struct SetCues {
    pub id: String,
    #[ts(type = "Cue[]")]
    pub cues: Value,
}
#[derive(Clone, Copy, schemars::JsonSchema, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Analysis {
    Done,
    Yours,
    NewCues,
    Waiting,
    Running,
    Failed,
}
#[derive(schemars::JsonSchema, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    Exact,
    Fuzzy,
}
#[derive(schemars::JsonSchema, Serialize, TS)]
pub struct SongRow {
    #[schemars(skip)]
    #[ts(optional = nullable)]
    pub media_kind: Option<String>,
    #[schemars(skip)]
    pub album: Option<String>,
    #[schemars(skip)]
    pub genre: Option<String>,
    #[schemars(skip)]
    pub year: Option<String>,
    pub rating: String,
    pub rating_source: String,
    #[schemars(skip)]
    pub visibility: Option<Visibility>,
    #[schemars(skip)]
    pub skip: bool,
    pub artist: Option<String>,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub energy: Option<f64>,
    pub cues: usize,
    pub cues_yours: bool,
    pub analysis: Analysis,
    #[ts(optional = nullable)]
    pub analysis_error: Option<String>,
    #[ts(optional = nullable)]
    pub analysis_error_code: Option<String>,
    pub on: Vec<String>,
    pub art: Option<String>,
    #[serde(rename = "match")]
    pub matched: Match,
    pub id: String,
    pub title: String,
    pub path: String,
    pub size: u64,
}
#[derive(schemars::JsonSchema, Serialize, TS)]
pub struct Page {
    pub did_you_mean: Option<String>,
    pub total: usize,
    pub songs: Vec<SongRow>,
}
#[derive(schemars::JsonSchema, Serialize, Deserialize, TS)]
pub struct Tags {
    #[ts(optional = nullable)]
    pub title: Option<String>,
    #[ts(optional = nullable)]
    pub artist: Option<String>,
    #[ts(optional = nullable)]
    pub album: Option<String>,
    #[ts(optional = nullable)]
    pub genre: Option<String>,
    #[ts(optional = nullable)]
    pub year: Option<String>,
    #[ts(optional = nullable)]
    pub track: Option<String>,
    #[ts(optional = nullable)]
    pub rating: Option<u8>,
}
#[derive(schemars::JsonSchema, Serialize, Deserialize, TS)]
pub struct Cue {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub seconds: f64,
    #[ts(optional = nullable)]
    pub number: Option<u16>,
}
#[derive(schemars::JsonSchema, Serialize, Deserialize, TS)]
pub struct Preparation {
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub cue_in: f64,
    pub cue_out: Option<f64>,
}
#[derive(schemars::JsonSchema, Serialize, TS)]
pub struct Song {
    #[ts(optional = nullable)]
    pub analysis_error: Option<String>,
    #[ts(optional = nullable)]
    pub analysis_error_code: Option<String>,
    pub rating: String,
    pub rating_source: String,
    pub id: String,
    pub title: String,
    pub path: String,
    pub size: u64,
    pub tags: Tags,
    pub cues: Vec<Cue>,
    #[ts(type = "[number, number, string, string][]")]
    pub dj_pads: Vec<(u16, f64, String, String)>,
    pub preparation: Preparation,
}
#[derive(schemars::JsonSchema, Serialize, TS)]
pub struct Stats {
    pub devices: usize,
    pub analysed: Option<usize>,
    pub waiting: usize,
    pub folders: usize,
    pub songs: usize,
    pub total_size: u64,
    pub last_scan: Option<u64>,
}
#[derive(Serialize, TS)]
pub struct Changed {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
}
#[derive(Serialize, TS, Default)]
pub struct Scan {
    pub job: String,
    pub folder: String,
    pub state: String,
    pub files_done: usize,
    pub files_total: Option<usize>,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub queued: usize,
    pub skipped_folders: usize,
    pub skipped_paths: Vec<String>,
    pub skipped_files: usize,
    #[ts(type = "string | null")]
    pub code: Option<amp_engine_sdk::ErrorCode>,
    pub message: Option<String>,
}
#[derive(Deserialize, TS)]
pub struct AddFolder {
    pub path: String,
    #[ts(optional)]
    pub scan: Option<bool>,
}
#[derive(Serialize, TS)]
pub struct FolderAdded {
    pub folder: String,
    pub job: Option<String>,
}
#[derive(Serialize, TS)]
pub struct ScanStarted {
    pub job: String,
    pub folders: usize,
}
#[derive(Deserialize, TS)]
pub struct ScanCancel {
    pub job: String,
}
#[derive(Deserialize, TS)]
pub struct ShareCatalog {
    #[ts(optional)]
    pub digest: Option<String>,
    #[ts(optional)]
    pub revision: Option<String>,
    pub offset: usize,
}
#[derive(Clone, Deserialize, Serialize, TS)]
pub struct CatalogTrack {
    // Optional normalized Genius descriptor, compact enough for catalog paging.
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
    pub analysis: Option<Analysis>,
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
    pub next_offset: Option<usize>,
}
#[derive(Serialize, TS)]
pub struct CatalogSummary {
    pub revision: String,
    pub total: usize,
}

#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct BrowseParams {
    #[ts(optional)]
    pub path: Option<String>,
}
#[derive(Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PlaceKind {
    Music,
    Home,
    Desktop,
    Downloads,
    Drive,
    Network,
    Root,
}
#[derive(Serialize, TS)]
pub struct MusicCandidate {
    pub path: String,
    pub songs: Option<u32>,
    pub added: bool,
}
#[derive(Serialize, TS)]
pub struct MusicSearch {
    pub folders: Vec<MusicCandidate>,
    pub partial: bool,
}
#[derive(Serialize, TS)]
pub struct Place {
    pub name: String,
    pub path: String,
    pub kind: PlaceKind,
    pub added: bool,
}
#[derive(Serialize, TS)]
pub struct BrowseDir {
    pub name: String,
    pub path: String,
    pub songs: Option<u32>,
    pub added: bool,
}
#[derive(Serialize, TS, Default)]
pub struct BrowseResult {
    pub path: Option<String>,
    pub parent: Option<String>,
    pub places: Vec<Place>,
    pub dirs: Vec<BrowseDir>,
    pub audio_here: u32,
    pub truncated: bool,
}

#[derive(Serialize, TS)]
pub struct CueSuggestion {
    pub suggestion: String,
    pub song: String,
    #[ts(type = "'add' | 'move' | 'replace'")]
    pub kind: String,
    #[ts(
        type = "{ slot?: number | null, position: number, kind: string, name: string, length?: number | null, color?: string | null }"
    )]
    pub cue: Value,
    #[ts(
        optional,
        type = "{ id: string, slot: number | null, position: number, name: string, set_by: string }"
    )]
    pub replaces: Option<Value>,
    pub source: String,
    pub reason: String,
    pub confidence: f64,
}
#[derive(Deserialize, TS)]
pub struct CueSuggestionAnswer {
    pub suggestion: String,
    #[ts(type = "'add' | 'replace' | 'skip' | 'never_for_song'")]
    pub action: String,
}
