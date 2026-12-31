mod accounts;
mod administration;
mod analysis;
mod catalog_sync;
mod collections;
mod connections;
mod controls;
mod delivery;
mod gateway;
mod hitlist;
mod server_shares;
mod social;
use accounts::{check_genius_catalog, profile_identity, profile_limits};
use analysis::relay;
use catalog_sync::{dj_identity, sync_device, sync_page};
use delivery::{stream, stream_for, stream_song};

const PASSWORD_FILE: &str = "admin.phc";
#[path = "../../password_guard.rs"]
mod access;
mod advisories;
mod advisory_lookup;
mod auth;
mod backup;
#[cfg(not(target_os = "android"))]
pub mod circles;
mod commands;
mod companion;
mod desktop;
mod discovery;
mod icq;
mod jellyfin;
mod key_link;
mod manual_pair;
mod music_upload;
mod pair_link;
#[cfg(not(target_os = "android"))]
mod partner;
#[cfg(not(target_os = "android"))]
mod partner_copy;
#[cfg(not(target_os = "android"))]
mod partner_jobs;
#[cfg(not(target_os = "android"))]
mod partner_mirror;
#[cfg(not(target_os = "android"))]
mod partner_plan;
#[cfg(not(target_os = "android"))]
mod partner_recovery;
#[cfg(not(target_os = "android"))]
mod partner_screen;
#[cfg(not(target_os = "android"))]
mod partner_send;
mod replay;
mod stream_variant;

mod metadata;
mod playback_sessions;
mod playlist_backup;
mod podcast_state;
mod profile_media;
mod web_ca;
mod web_grants;
mod web_server;
mod web_setup;
pub mod web_view;
pub use pair_link::{pair_intent, parse_pair_link};
pub mod launcher;
pub mod transport;
pub mod wire;
use amp_engine_sdk::*;
pub use backup::apply_pending;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::SigningKey;
use rand::rngs::OsRng;
use serde_json::{Value, json};
use std::{
    io::Write,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use wire::*;
type Result<T> = std::result::Result<T, ApiError>;
fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the server parameters.")
}
#[cfg(any(test, target_os = "android"))]
async fn request_lan_permission(
    prompt: impl FnOnce() -> Option<String> + Send + 'static,
) -> Result<()> {
    // The Android callback waits for a human. Keep Tokio workers and multicast free.
    let response = tokio::task::spawn_blocking(prompt)
        .await
        .map_err(|_| failed())?;
    if response.as_deref() == Some("granted") {
        return Ok(());
    }
    Err(ApiError::new(
        ErrorCode::Denied,
        "Allow Local network in Android Settings → Apps → AMP Verse → Permissions, then try again.",
    ))
}
fn denied() -> ApiError {
    ApiError::new(ErrorCode::Denied, "Access was denied.")
}
fn failed() -> ApiError {
    ApiError::new(ErrorCode::Failed, "Server operation failed.")
}
fn atomic(dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
    temp.write_all(data).map_err(|_| failed())?;
    temp.as_file().sync_all().map_err(|_| failed())?;
    temp.persist(dir.join(name)).map_err(|_| failed())?;
    Ok(())
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
// A transport marker, never an address supplied by a peer.
const IROH_PEER: SocketAddr = SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), 0);
fn away_method(packet: &Value) -> bool {
    match packet["method"].as_str() {
        Some(
            "sync" | "stream" | "bookshelf" | "podcast_state" | "playback_sessions" | "icq"
            | "device_playlists" | "renew_start" | "renew_finish",
        ) => true,
        Some("profile_call") => matches!(
            packet["params"]["method"].as_str(),
            Some(
                "profiles"
                    | "share_items"
                    | "share_delete_station"
                    | "profile_rename"
                    | "profile_mood"
            )
        ),
        _ => false,
    }
}
struct InternetTask(tokio::task::JoinHandle<()>);
impl Drop for InternetTask {
    fn drop(&mut self) {
        self.0.abort()
    }
}
fn lan(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => a.is_loopback() || a.is_private(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local(),
    }
}
fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| bad())
}
fn ok(o: Outcome) -> Result<Value> {
    match o {
        Outcome::Ok(v) => Ok(v),
        Outcome::Error(e) => Err(e),
    }
}
struct Listener {
    task: tokio::task::JoinHandle<()>,
    certificate: String,
    address: SocketAddr,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort()
    }
}
#[derive(Default)]
pub struct Server {
    collections: collections::State,
    delivery: delivery::State,
    catalog_sync: catalog_sync::State,
    playback: playback_sessions::Sessions,

    advisories: advisories::Job,
    launcher_previous: Value,
    boot: Option<std::time::Instant>,
    commands: commands::Commands,
    poller: Option<companion::Poll>,
    host: bool,
    desktop: bool,
    remote_enabled: Option<Box<dyn Fn() -> bool + Send + std::marker::Sync>>,
    local_only: bool,
    auth: Option<auth::Auth>,
    #[cfg(not(target_os = "android"))]
    partners: Option<auth::Auth>,
    #[cfg(not(target_os = "android"))]
    partner_poll: Option<partner_send::Poll>,
    #[cfg(not(target_os = "android"))]
    partner_jobs: partner_jobs::Jobs,
    #[cfg(not(target_os = "android"))]
    partner_timer: Option<partner_mirror::Timer>,
    internet: Option<InternetTask>,
    listener: Option<Listener>,
    advertisement: Option<discovery::Mdns>,
    cache: discovery::Cache,
    sessions: std::collections::HashSet<String>,
    has_acoustid_key: Option<bool>,
    share_unlocks: std::collections::HashMap<String, std::time::Instant>,
    admin: access::Guard,
    peer: Option<Peer>,
    web: Option<web_server::Gateway>,
    vpn_candidate: Option<(std::time::Instant, std::net::Ipv4Addr)>,
    admin_status: Option<(std::time::Instant, Value)>,
    key: Option<SigningKey>,
    profile: PathBuf,
}
#[cfg(all(not(test), not(target_os = "android")))]
fn vault(peer: &Peer) -> Result<keyring::Entry> {
    keyring::Entry::new("cloud.gitwide.ampverse.device", &peer.device).map_err(|_| failed())
}
#[cfg(target_os = "android")]
type MobileVault = Box<dyn Fn(Value) -> Option<String> + Send + std::marker::Sync>;
#[cfg(target_os = "android")]
static MOBILE_VAULT: std::sync::OnceLock<MobileVault> = std::sync::OnceLock::new();
#[cfg(target_os = "android")]
static AUTO_VAULT: std::sync::OnceLock<MobileVault> = std::sync::OnceLock::new();
#[cfg(target_os = "android")]
pub fn register_auto_vault(
    f: impl Fn(Value) -> Option<String> + Send + std::marker::Sync + 'static,
) {
    let _ = AUTO_VAULT.set(Box::new(f));
}
#[cfg(target_os = "android")]
pub fn register_vault(f: impl Fn(Value) -> Option<String> + Send + std::marker::Sync + 'static) {
    let _ = MOBILE_VAULT.set(Box::new(f));
}
#[cfg(target_os = "android")]
fn mobile_key(peer: &Peer, key: Option<&SigningKey>) -> Result<SigningKey> {
    let encoded = MOBILE_VAULT
        .get()
        .or_else(|| AUTO_VAULT.get().filter(|_| key.is_none()))
        .ok_or_else(failed)?(
        json!({"device":peer.device,"save":key.map(|k|STANDARD.encode(k.to_bytes()))}),
    )
    .ok_or_else(failed)?;
    restore_device_key(&peer.device, encoded)
}
#[cfg(any(test, target_os = "android"))]
fn restore_device_key(device: &str, encoded: String) -> Result<SigningKey> {
    use sha2::{Digest, Sha256};
    let bytes = STANDARD.decode(encoded).map_err(|_| failed())?;
    let restored = SigningKey::from_bytes(&bytes.try_into().map_err(|_| failed())?);
    if format!("{:x}", Sha256::digest(restored.verifying_key().as_bytes())) != device {
        return Err(failed());
    }
    Ok(restored)
}
impl Server {
    pub fn new(host: bool) -> Self {
        Self {
            host,
            ..Self::default()
        }
    }
    async fn run(&mut self, ctx: &Ctx, r: Request) -> Result<Value> {
        let m = r.method.as_str();
        let p = r.params;
        let caller = match &r.origin {
            Origin::Engine { engine } => engine.as_str(),
            _ => "",
        };
        self.refresh_remote(ctx)?;
        if m == "desktop_host" && caller == "addons" && self.desktop {
            return self.desktop_host(ctx, p).await;
        }
        if self.local_only && !self.host && m != "library_host" {
            return Err(ApiError::new(
                ErrorCode::NotInstalled,
                "Turn on Remote to connect to a server.",
            ));
        }
        if m == "downloader_ready" {
            if caller != "addons" {
                return Err(denied());
            }
            return ok(ctx
                .ask("downloader", "sync_sources", self.source_snapshot(ctx))
                .await);
        }
        if m == "library_host" {
            return if caller == "library" {
                Ok(json!(self.host))
            } else {
                Err(denied())
            };
        }
        if m == "dj_scope" {
            return self.dj_scope_request(ctx, caller).await;
        }
        if m == "dj_sources" {
            return self.dj_source_request(ctx, p, r.origin).await;
        }
        if m == "icq" {
            return self.local_icq_request(ctx, p, r.origin).await;
        }
        if m == "playback_sessions" {
            if !matches!(r.origin, Origin::LocalUi) {
                return Err(denied());
            }
            return self.playback_sessions(ctx, p).await;
        }
        if m == "podcast_state" {
            return self.podcast_request(ctx, p, caller, &r.origin).await;
        }
        if m == "bookshelf" {
            return self.book_request(ctx, p, caller, &r.origin).await;
        }
        #[cfg(not(target_os = "android"))]
        if m == "partner_tick" {
            if caller != "server" || !self.host {
                return Err(denied());
            }
            return partner_mirror::tick(ctx, &mut self.partner_jobs, p, now() * 1000);
        }
        if m == "web_admin" && caller == "server" && self.host {
            return self.web_request(ctx, p).await;
        }
        if m == "device_playlists" && !caller.is_empty() {
            return self.list_request(ctx, p, caller).await;
        }
        if m == "profile_call" {
            return self.profile_request(ctx, p, caller).await;
        }
        if m == "incoming" && caller == "server" && self.host {
            return self.receive_packet(ctx, p).await;
        }
        if !self.host && (m == "stream_read" || m == "auto_catalog") {
            return self.read_remote(ctx, p, m, caller, &r.origin).await;
        }
        if !self.host
            && caller == "library"
            && matches!(
                m,
                "catalog_source"
                    | "fetch_catalog"
                    | "upload_song"
                    | "upload_result"
                    | "backup_playlists"
                    | "backup_audio"
            )
        {
            return self.library_request(ctx, p, m).await;
        }
        if caller == "genius" && m == "keys_changed" {
            self.has_acoustid_key = p["has_acoustid_key"].as_bool();
            ctx.announce(
                "server.keys_changed",
                json!({"has_acoustid_key":self.has_acoustid_key,"updated":now()}),
            );
            return Ok(Value::Null);
        }
        if !self.host
            && !cfg!(target_os = "android")
            && caller == "genius"
            && matches!(m, "key_status" | "shared_keys" | "offer_key")
        {
            return self.desktop_request(ctx, m, p).await;
        }
        if !self.host
            && caller == "genius"
            && matches!(m, "genius_request" | "has_song" | "has_songs")
        {
            return self.analysis_request(ctx, p, m).await;
        }
        if !matches!(r.origin, Origin::LocalUi) {
            return Err(denied());
        }
        self.local_control(ctx, m, p).await
    }
}
#[async_trait::async_trait]
impl Engine for Server {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "server".parse().unwrap(),
            version: env!("CARGO_PKG_VERSION").into(),
            module: None,
            topic_permissions: Default::default(),
            depends_on: vec![],
            topics: vec![
                "server.command".into(),
                "server.launcher".into(),
                #[cfg(not(target_os = "android"))]
                "server.partners".into(),
                "server.partner_status".into(),
                "server.job".into(),
                "server.copy".into(),
                "server.access_request".into(),
                "server.access".into(),
                "server.web_status".into(),
                "server.summary_changed".into(),
                "server.keys_changed".into(),
                "server.upload_progress".into(),
            ],
            methods: [
                "desktop_host",
                "upload_song",
                "backup_playlists",
                "device_playlists",
                "upload_result",
                "backup_audio",
                "bookshelf",
                "podcast_state",
                "playback_sessions",
                "icq",
                "dj_sources",
                "uploads",
                "delete_upload",
                "hitlist",
                "edit_hitlist",
                "lab_editor",
                "web_status",
                "web_pair_code",
                "genius_ratings",
                "launcher_status",
                "set_launcher",
                #[cfg(not(target_os = "android"))]
                "partners",
                #[cfg(not(target_os = "android"))]
                "partner_invite",
                #[cfg(not(target_os = "android"))]
                "partner_connect",
                #[cfg(not(target_os = "android"))]
                "partner_set",
                #[cfg(not(target_os = "android"))]
                "partner_unpair",
                #[cfg(not(target_os = "android"))]
                "partner_playlists",
                #[cfg(not(target_os = "android"))]
                "partner_folders",
                #[cfg(not(target_os = "android"))]
                "partner_tick",
                #[cfg(not(target_os = "android"))]
                "copy_estimate",
                #[cfg(not(target_os = "android"))]
                "copy",
                #[cfg(not(target_os = "android"))]
                "jobs",
                #[cfg(not(target_os = "android"))]
                "job_control",
                #[cfg(not(target_os = "android"))]
                "copy_pause",
                #[cfg(not(target_os = "android"))]
                "copy_resume",
                #[cfg(not(target_os = "android"))]
                "copy_cancel",
                #[cfg(not(target_os = "android"))]
                "access_requests",
                #[cfg(not(target_os = "android"))]
                "access_answer",
                #[cfg(not(target_os = "android"))]
                "access_ask",
                #[cfg(not(target_os = "android"))]
                "partner_catalog",
                #[cfg(not(target_os = "android"))]
                "playlist_targets",
                #[cfg(not(target_os = "android"))]
                "send_playlist",
                "device_invite",
                "pair_start",
                "pair_finish",
                "connect",
                "pair_lan",
                "discover",
                "resolve_pair_link",
                "web_admin",
                "ui_session",
                "unpair",
                "set_role",
                "set_controller_media",
                "set_desktop_keys",
                "key_status",
                "shared_keys",
                "offer_key",
                "keys_changed",
                "admin",
                "admin_claim",
                "admin_unlock",
                "control",
                "devices",
                "revoke",
                "sync",
                "backup_now",
                "backups",
                "restore",
                "remote_status",
                "jellyfin_status",
                "jellyfin_mapping",
                "jellyfin_login",
                "jellyfin_logout",
                "renew_access",
                "set_remote",
                "connection_log",
                "set_admin",
                "set_lan",
                "companion_status",
                "enable_companion",
                "pair_companion",
                "allow_companion",
                "accept_commands",
                "profile_call",
                "dj_scope",
                "incoming",
                "library_host",
                "downloader_ready",
                "catalog_source",
                "fetch_catalog",
                "auto_catalog",
                "stream_read",
                "genius_request",
                "has_song",
                "has_songs",
            ]
            .map(|m| {
                let mut s = MethodSpec::local(m);
                if matches!(
                    m,
                    "profile_call" | "dj_scope" | "library_host" | "downloader_ready"
                ) {
                    s.allowed = vec![OriginKind::Engine];
                }
                if m == "podcast_state" {
                    s.allowed = vec![OriginKind::Engine, OriginKind::Addon];
                    s.permission = Some("library.read".into());
                    s.addon_doc = Some(AddonDoc {
                        params: json!({"type":"object"}),
                        reply: json!({"type":"object"}),
                        params_example: json!({}),
                        reply_example: json!({"owner":"profile","progress":{}}),
                    });
                }
                if m == "bookshelf" {
                    s.allowed = vec![OriginKind::Engine, OriginKind::Addon];
                    s.permission = Some("library.read".into());
                    s.addon_doc = Some(AddonDoc {
                        params: json!({"type":"object","required":["op"]}),
                        reply: json!({}),
                        params_example: json!({"op":"list"}),
                        reply_example: json!(null),
                    });
                }
                if matches!(m, "device_playlists" | "dj_sources") {
                    s.allowed.push(OriginKind::Engine);
                }
                if matches!(m, "upload_song" | "backup_audio") {
                    s.allowed.push(OriginKind::Engine);
                }
                if matches!(m, "upload_result" | "backup_playlists" | "backup_audio") {
                    s.allowed = vec![OriginKind::Engine];
                }
                s.timeout_ms = if matches!(m, "upload_song" | "backup_playlists" | "backup_audio") {
                    600000
                } else if m == "discover" && !cfg!(target_os = "android") {
                    4000
                } else {
                    130000
                };
                if matches!(
                    m,
                    "incoming"
                        | "partner_tick"
                        | "desktop_host"
                        | "web_admin"
                        | "catalog_source"
                        | "key_status"
                        | "shared_keys"
                        | "offer_key"
                        | "keys_changed"
                        | "fetch_catalog"
                        | "genius_request"
                        | "has_song"
                        | "has_songs"
                        | "stream_read"
                ) {
                    s.allowed = vec![OriginKind::Engine]
                }
                s
            })
            .into(),
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<()> {
        self.boot = Some(std::time::Instant::now());
        self.restart_iroh(&ctx);
        let dir = ctx.data_dir();
        std::fs::create_dir_all(&dir).map_err(|_| failed())?;
        self.profile = dir
            .parent()
            .and_then(Path::parent)
            .ok_or_else(failed)?
            .to_owned();
        if self.host {
            self.auth = Some(auth::Auth::open(&dir)?);
            self.collections.host_lists.start(ctx.clone());
            self.advisories
                .set(&ctx, ctx.settings().get()["genius_ratings"] == true);
            #[cfg(not(target_os = "android"))]
            {
                self.partner_jobs.recover(&ctx)?;
                self.partner_poll = Some(partner_send::poll(ctx.clone()));
                self.partner_timer = Some(partner_mirror::timer(ctx.clone()));
            }
            if ctx.settings().get()["lan"] == true
                || dir.join("devices.sqlite3").exists()
                    && !self
                        .registry()?
                        .devices()
                        .as_array()
                        .is_none_or(Vec::is_empty)
            {
                self.listen(&ctx).await?;
            }
        } else {
            self.local_only = self
                .remote_enabled
                .as_ref()
                .is_some_and(|enabled| !enabled());
            if !self.local_only {
                self.restore_peer(&ctx)?;
            }
        }
        // A port conflict must not prevent desktop playback or access to settings.
        if self.desktop
            && ctx.settings().get()["desktop_host"]["enabled"] == true
            && self.begin_sharing(&ctx).await.is_err()
        {
            self.end_sharing();
        }
        if self.host || self.peer.is_some() {
            self.attach_catalog(&ctx, true);
        }
        self.poll(&ctx)
    }
    async fn handle(&mut self, r: Request, ctx: &Ctx) -> Outcome {
        match self.run(ctx, r).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.collections = Default::default();
        self.delivery = Default::default();
        self.catalog_sync = Default::default();
        self.internet = None;
        #[cfg(not(target_os = "android"))]
        {
            self.partner_poll = None;
            self.partner_timer = None;
            self.partner_jobs = Default::default();
        }
        self.poller = None;
        self.advertisement = None;
        self.sessions.clear();
        self.share_unlocks.clear();
        self.web = None;
        self.listener = None;
        self.advisories = Default::default();
        self.playback = Default::default();
        self.key = None
    }
}
#[cfg(test)]
mod tests;
