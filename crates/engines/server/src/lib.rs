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
            Some("profiles" | "share_items" | "profile_rename")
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
    mirror: metadata::Mirror,
    playback: playback_sessions::Sessions,
    catalog_generation: std::sync::Arc<()>,
    media: transport::media::Media,
    jellyfin: Option<jellyfin::Session>,

    playlist_transfers: playlist_backup::Transfers,
    host_lists: playlist_backup::HostLists,
    advisories: advisories::Job,
    uploads: music_upload::Uploads,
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
    fn attach_catalog(&mut self, ctx: &Ctx, resume: bool) {
        let settings = ctx.settings().get();
        let scope = self
            .peer
            .as_ref()
            .filter(|_| !self.host && settings["metadata_revoked"] != true)
            .map(|peer| {
                let pair = dj_identity(&peer.certificate, &peer.device);
                dj_identity(
                    &pair,
                    settings["catalog_epoch"].as_str().unwrap_or_default(),
                )
            });
        // Invalidate startup retries on a new pairing, disconnect or role change.
        self.catalog_generation = std::sync::Arc::new(());
        if !resume || scope.is_none() {
            let _ = replay::clear(&ctx.data_dir());
        }
        let changed_scope = self.mirror.scope != scope;
        self.mirror.scope = scope.clone();
        if (!resume && changed_scope) || (!self.host && scope.is_none()) {
            self.jellyfin = None;
            self.apply_sources(ctx, json!([]));
        }
        if !self.host {
            self.refresh_metadata(ctx, !resume || scope.is_none());
        }
        let generation = std::sync::Arc::downgrade(&self.catalog_generation);
        let params = if self.host {
            json!({"host":discovery::name(ctx)})
        } else if scope.is_some() {
            json!({"name":settings["server_name"].as_str().unwrap_or("Server"),"scope":scope,"resume":resume})
        } else {
            json!({})
        };
        let ctx = ctx.clone();
        tokio::spawn(async move {
            for delay in [0, 100, 500, 1500, 5000, 15000] {
                if delay > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                if generation.upgrade().is_none() {
                    break;
                }
                match ctx.ask("library", "attach_catalog", &params).await {
                    Outcome::Error(e)
                        if matches!(e.code, ErrorCode::NotInstalled | ErrorCode::Busy) =>
                    {
                        continue;
                    }
                    _ => break,
                }
            }
        });
    }
    fn registry(&mut self) -> Result<&mut auth::Auth> {
        self.auth.as_mut().ok_or_else(denied)
    }
    fn web_enabled(&self, ctx: &Ctx) -> bool {
        let settings = ctx.settings().get();
        self.host
            && settings["lan"] == true
            && settings["web"]["lan_enabled"] != false
            && launcher::has_web_assets()
    }
    fn restart_iroh(&mut self, ctx: &Ctx) {
        self.internet = None;
        if self.host && ctx.settings().get()["remote"]["mode"] == "iroh" && !cfg!(test) {
            let ctx = ctx.clone();
            self.internet = Some(InternetTask(tokio::spawn(async move {
                #[cfg(not(test))]
                let Ok(Ok(seed)) = tokio::task::spawn_blocking({
                    let dir = ctx.data_dir();
                    move || transport::endpoint_secret(&dir)
                })
                .await
                else {
                    return;
                };
                #[cfg(test)]
                let seed = [0; 32];
                if transport::iroh_link::listen(ctx, seed).await.is_err() {
                    eprintln!("AMP internet connection unavailable");
                }
            })));
        }
    }
    async fn listen(&mut self, ctx: &Ctx) -> Result<&Listener> {
        if !self.host {
            return Err(denied());
        }
        if self.listener.is_none() {
            #[cfg(test)]
            let bind: SocketAddr = "127.0.0.1:0".parse().unwrap();
            #[cfg(not(test))]
            let bind: SocketAddr = std::env::var("AMP_PAIR_BIND")
                .unwrap_or_else(|_| {
                    SocketAddr::new(
                        if ctx.settings().get()["lan"] == true {
                            amp_engine_sdk::lan::local_ip()
                        } else {
                            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
                        },
                        18791,
                    )
                    .to_string()
                })
                .parse()
                .map_err(|_| bad())?;
            if !lan(bind.ip()) {
                return Err(denied());
            }
            let (task, certificate, address) = transport::listen(ctx.clone(), bind).await?;
            if ctx.settings().get()["lan"] == true && discovery::same_lan(address.ip()) {
                self.advertisement = Some(discovery::advertise(ctx, address, &certificate)?);
            }
            self.listener = Some(Listener {
                task,
                certificate,
                address,
            });
            // A busy HTTPS port must not take down the local admin console.
            if self.web_enabled(ctx) && self.ensure_gateway(ctx).await.is_err() {
                ctx.announce("server.web_status", json!({"running":false}));
            }
        }
        self.listener.as_ref().ok_or_else(failed)
    }
    async fn invite(&mut self, ctx: &Ctx, controller: bool) -> Result<Value> {
        let l = self.listen(ctx).await?;
        let address = l.address.to_string();
        let certificate = l.certificate.clone();
        let fingerprint = transport::fingerprint(&certificate)?;
        let code = if controller {
            self.registry()?.issue(now(), true)?
        } else {
            self.registry()?.pair_start(now())?
        };
        let link = controller.then(|| format!("ampverse://{address}?fp={fingerprint}&code={code}"));
        let payload = link.clone().unwrap_or_else(|| {
            json!({"address":address,"certificate":certificate,"code":code}).to_string()
        });
        let qr_svg = qrcode::QrCode::new(payload)
            .map_err(|_| failed())?
            .render::<qrcode::render::svg::Color>()
            .build();
        Ok(json!(Invite {
            link,
            code,
            address,
            certificate,
            fingerprint,
            qr_svg
        }))
    }
    fn finish(&mut self, p: Value) -> Result<Value> {
        let p: PairFinish = parse(p)?;
        let device = self
            .registry()?
            .pair_finish(&p.code, &p.device_key, now())?;
        Ok(json!({"device":device}))
    }
    async fn connect(&mut self, ctx: &Ctx, p: Value, own: bool) -> Result<Value> {
        if self.host {
            return Err(denied());
        }
        let short = p["link"].as_str().and_then(parse_pair_link);
        let own = own || short.is_some();
        let manual = !own
            && (!p["link"].is_null()
                || (p.get("fingerprint").is_some() && p.get("certificate").is_none()));
        let Connect {
            address,
            certificate,
            code,
        } = if let Some(link) = short {
            let address = link["host"]
                .as_str()
                .and_then(|h| h.parse::<std::net::IpAddr>().ok())
                .zip(link["port"].as_u64())
                .map(|(ip, port)| SocketAddr::new(ip, port as u16));
            let (address, certificate) = if let Some(address) = address {
                // A VPN client may route to a different subnet. The server checks
                // the source network and code policy before accepting pair_lan.
                if !discovery::private(address.ip()) {
                    return Err(denied());
                }
                let certificate = manual_pair::certificate(address, link["fp"].as_str()).await?;
                (address, certificate)
            } else {
                let rows = self.cache.resolve(parse(link)?).await?;
                if rows.as_array().is_none_or(|v| v.len() != 1) {
                    return Err(ApiError::new(
                        ErrorCode::Denied,
                        "More than one server matches. Enter its IP and port.",
                    ));
                }
                let address: SocketAddr = parse(rows[0]["address"].clone())?;
                if !discovery::same_lan(address.ip()) {
                    return Err(denied());
                }
                (address, self.cache.pin(address, &rows[0]["fingerprint"])?)
            };
            if self
                .peer
                .as_ref()
                .is_some_and(|peer| peer.certificate != certificate)
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Server identity changed. Verify the server before pairing again.",
                ));
            }
            Connect {
                address,
                certificate,
                code: String::new(),
            }
        } else if own {
            let address: SocketAddr = parse(p["address"].clone())?;
            if !discovery::same_lan(address.ip()) {
                return Err(denied());
            }
            Connect {
                address,
                certificate: self.cache.pin(address, &p["fingerprint"])?,
                code: String::new(),
            }
        } else if manual {
            let (address, fp, code) = manual_pair::parse_manual(&p)?;
            Connect {
                address,
                certificate: manual_pair::certificate(address, Some(&fp)).await?,
                code,
            }
        } else {
            parse(p)?
        };
        if !lan(address.ip()) || certificate.len() > 8192 {
            return Err(bad());
        }
        let key = auth::device_key()?;
        let public = STANDARD.encode(key.verifying_key().to_bytes());
        let packet = if own {
            json!({"method":"pair_lan","params":{"name":discovery::name(ctx),"device_key":public}})
        } else if manual {
            json!({"method":"pair_controller","params":{"name":discovery::name(ctx),"device_key":public,"code":code}})
        } else {
            json!({"method":"pair_finish","params":{"code":code,"device_key":public}})
        };
        let v = transport::send(address, &certificate, packet).await?;
        let device = v["device"].as_str().ok_or_else(failed)?.to_owned();
        let peer = Peer {
            address,
            certificate,
            device,
        };
        #[cfg(all(not(test), not(target_os = "android")))]
        vault(&peer)?
            .set_secret(&key.to_bytes())
            .map_err(|_| failed())?;
        let mut s = ctx.settings().get();
        #[cfg(target_os = "android")]
        mobile_key(&peer, Some(&key))?;
        s["catalog_epoch"] = json!(format!("{:032x}", rand::random::<u128>()));
        s["remote"] = Value::Null;
        s["metadata_policy"] = Value::Null;
        s["metadata_revoked"] = json!(false);
        s["peer"] = json!(peer);
        s["server_name"] = v["name"].clone();
        s["admin_set"] = v["admin_set"].clone();
        s["controller"] = json!(own || manual);
        // Pairing a different server invalidates the previous server's fallback.
        s["remote"] = Value::Null;
        ctx.settings().set(s)?;
        self.admin_status = None;
        self.has_acoustid_key = v["has_acoustid_key"].as_bool();
        self.peer = Some(peer);
        self.key = Some(key);
        Ok(v)
    }
    async fn send(&self, ctx: &Ctx, m: &str, p: Value) -> Result<Value> {
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        let key = self.key.as_ref().ok_or_else(denied)?;
        let packet = auth::sign(key, &peer.device, m, p, now());
        let result = match transport::send_paired(ctx, peer, packet).await {
            Err(e) if m == "sync" && e.code == ErrorCode::Denied => {
                let mut cfg = ctx.settings().get();
                if !cfg["dj_source"].is_null() {
                    cfg["dj_source"] = Value::Null;
                    ctx.settings().set(cfg)?;
                }
                return Err(e);
            }
            other => other?,
        };
        if m == "sync" {
            let mut cfg = ctx.settings().get();
            let changed = result.get("direct_address").is_some_and(|address| {
                transport::apply_advertised(&mut cfg, address, &result["iroh_id"])
            });
            let scope = result["dj_owner"].as_str().map(|owner| json!({"peer":dj_identity(&peer.certificate,&peer.device),"owner":owner})).unwrap_or_default();
            if changed || cfg["dj_source"] != scope {
                cfg["dj_source"] = scope;
                ctx.settings().set(cfg)?;
            }
        }
        Ok(result)
    }
    async fn current_admin_set(&mut self, ctx: &Ctx) -> Value {
        if self.host {
            return Value::Bool(ctx.data_dir().join(PASSWORD_FILE).exists());
        }
        let (Some(peer), Some(key)) = (&self.peer, &self.key) else {
            return ctx.settings().get()["admin_set"].clone();
        };
        if let Some((at, value)) = &self.admin_status
            && at.elapsed().as_secs() < 30
        {
            return value.clone();
        }
        // Never route an admin probe over an away-from-home fallback.
        let mut value = self
            .admin_status
            .as_ref()
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| ctx.settings().get()["admin_set"].clone());
        if lan(peer.address.ip()) {
            let packet = auth::sign(key, &peer.device, "admin_status", json!({}), now());
            if let Ok(Ok(reply)) = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                transport::send(peer.address, &peer.certificate, packet),
            )
            .await
                && reply["admin_set"].is_boolean()
            {
                value = reply["admin_set"].clone();
                if reply["admin"] == true {
                    self.sessions.insert(peer.device.clone());
                } else {
                    self.sessions.remove(&peer.device);
                }
            }
        }
        self.admin_status = Some((std::time::Instant::now(), value.clone()));
        value
    }

    async fn incoming(&mut self, ctx: &Ctx, peer: SocketAddr, packet: &Value) -> Result<Value> {
        let internet = peer == IROH_PEER;
        if internet && ctx.settings().get()["remote"]["mode"] != "iroh" {
            return Err(denied());
        }
        let local = !internet && lan(peer.ip());
        let method = packet["method"].as_str().ok_or_else(bad)?;
        // A routed address is only a setup hint. It never authorizes the peer.
        if local
            && matches!(method, "pair_lan" | "sync" | "renew_start")
            && let std::net::IpAddr::V4(ip) = peer.ip().to_canonical()
            && ip.is_private()
            && !discovery::same_lan(peer.ip())
        {
            self.vpn_candidate = Some((std::time::Instant::now(), ip));
        }
        #[cfg(not(target_os = "android"))]
        if let Some(operation) = method.strip_prefix("partner_") {
            return self.partner_packet(ctx, peer, operation, packet).await;
        }
        if internet && !away_method(packet) {
            return Err(denied());
        }
        let p = packet["params"].clone();
        if matches!(method, "pair_lan" | "pair_controller") {
            let cfg = ctx.settings().get();
            if method == "pair_lan"
                && (cfg["require_lan_code"] == true
                    || !(discovery::same_lan(peer.ip()) || discovery::trusted_vpn(&cfg, peer.ip())))
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Use a new Android pairing link from the server.",
                ));
            }
            if !local || (method == "pair_lan" && cfg["lan"] != true) {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Pair on the same Wi-Fi as the server.",
                ));
            }
            let public = p["device_key"].as_str().ok_or_else(bad)?;
            let name = Some(p["name"].as_str().ok_or_else(bad)?);
            let device = if method == "pair_controller" {
                self.registry()?
                    .redeem(p["code"].as_str().ok_or_else(bad)?, public, now(), name)?
            } else {
                self.registry()?.register(public, name, now())?
            };
            // The registry has authenticated a new controller. Do not expose its library
            // until Remote has durably attached a restricted device profile.
            if let Outcome::Error(e) = ctx
                .ask(
                    "remote",
                    "profile_dispatch",
                    json!({"method":"restrict_pair","device":device,"name":name,"params":{}}),
                )
                .await
            {
                self.registry()?.revoke(&device)?;
                return Err(e);
            }
            let has = self.server_key_status(ctx).await;
            return Ok(
                json!({"device":device,"name":discovery::name(ctx),"admin_set":ctx.data_dir().join("admin.phc").exists(),"has_acoustid_key":has}),
            );
        }
        if method == "pair_finish" {
            if !local {
                return Err(denied());
            }
            let mut response = self.finish(p)?;
            response["has_acoustid_key"] = json!(self.server_key_status(ctx).await);
            return Ok(response);
        }
        let config = ctx.settings().get();
        let local = !internet
            && (peer.ip().is_loopback()
                || discovery::trusted_vpn(&config, peer.ip())
                || discovery::same_lan(peer.ip()));
        let renewing = matches!(method, "renew_start" | "renew_finish");
        if !local
            && !internet
            && (!matches!(
                config["remote"]["mode"].as_str(),
                Some("manual" | "direct" | "tailscale" | "tunnel")
            ) || (!renewing
                && !matches!(method, "sync" | "stream" | "bookshelf" | "podcast_state")))
        {
            return Err(denied());
        }
        let device = self.registry()?.verify_request(
            packet,
            local,
            now(),
            if renewing {
                0
            } else {
                auth::away_days(&config)
            },
        )?;
        if renewing {
            let registry = self.registry()?;
            if registry.controller(&device)?.is_none() || !registry.controller_media(&device)? {
                return Err(denied());
            }
            let token = if method == "renew_finish" {
                Some(p["challenge"].as_str().ok_or_else(bad)?)
            } else {
                None
            };
            let result = registry.renew(&device, token, now())?;
            if result["renewed"] == true && Self::has_household(ctx)? {
                ok(ctx
                    .ask(
                        "remote",
                        "profile_dispatch",
                        json!({"method":"handshake","device":device,"params":{}}),
                    )
                    .await)?;
                self.refresh_authority(ctx, &device).await?;
            }
            return Ok(result);
        }
        let grant = config["companion"].get(&device);
        if method == "companion" {
            if !local || config["companion_enabled"] == false || grant != Some(&Value::Bool(true)) {
                return Err(denied());
            }
            return self.action(ctx, p).await;
        }
        if grant.is_some() {
            return Err(denied());
        }
        if matches!(
            method,
            "ui_session"
                | "admin_status"
                | "profile_call"
                | "offer_key"
                | "shared_keys"
                | "key_status"
        ) || (method == "genius_request" && p["method"] == "setup")
        {
            self.refresh_authority(ctx, &device).await?;
        }
        if method == "ui_session" {
            return self.issue_view(ctx, device, peer.ip()).await;
        }
        if method == "music_chunk" {
            if !self.host || !local {
                return Err(denied());
            }
            let name = if p["sha256"].is_string() {
                self.registry()?.device_name(&device)?
            } else {
                String::new()
            };
            return self.uploads.receive(ctx, &device, &name, p).await;
        }
        if method == "profile_call" {
            if (!local && !internet)
                || self.registry()?.controller(&device)?.is_none()
                || (internet && !self.registry()?.controller_media(&device)?)
            {
                return Err(denied());
            }
            let name = self.registry()?.device_name(&device)?;
            let method = p["method"].as_str().ok_or_else(bad)?;
            if !(matches!(method, "profiles" | "device_rename")
                || method.starts_with("profile_")
                || matches!(
                    method,
                    "borders"
                        | "requests"
                        | "share_items"
                        | "share_request"
                        | "share_grant"
                        | "share_decline"
                        | "share_grants"
                        | "share_revoke"
                ))
                || method == "profile_dispatch"
            {
                return Err(denied());
            }
            let reply=ok(ctx.ask("remote","profile_dispatch",json!({"method":method,"params":p["params"],"device":device,"name":name,"ip":peer.ip(),"admin":!internet && self.sessions.contains(&device)})).await)?;
            return Ok(metadata::conditional(&p, reply));
        }
        if method == "admin_status" {
            if !local {
                return Err(denied());
            }
            return Ok(
                json!({"admin_set": ctx.data_dir().join(PASSWORD_FILE).exists(),"admin":self.sessions.contains(&device)}),
            );
        }
        if matches!(method, "key_status" | "shared_keys" | "offer_key") {
            if !local || p["desktop"] != true {
                return Err(denied());
            }
            return self.desktop_exchange(ctx, &device, method, p).await;
        }
        let role = self.registry()?.controller(&device)?;
        if matches!(method, "playlist_backup" | "device_playlists") {
            if (!local && !internet)
                || !self.host
                || role.is_none()
                || !self.registry()?.controller_media(&device)?
            {
                return Err(denied());
            }
            return if method == "playlist_backup" {
                let ack = self.playlist_transfers.accept(ctx, &device, &p)?;
                if ack["changed"].is_boolean() {
                    Self::register_snapshot(ctx, &device).await?;
                }
                Ok(ack)
            } else {
                self.device_playlists(ctx, Some(&device), &p)
                    .await
                    .map(|v| metadata::conditional(&p, v))
            };
        }
        if method == "backup_audio" {
            if !self.host
                || !local
                || (role.is_some() && !self.registry()?.controller_media(&device)?)
            {
                return Err(denied());
            }
            let name = self.registry()?.device_name(&device)?;
            return music_upload::blocks::receive(ctx, &device, &name, p).await;
        }
        if method == "icq" {
            if !self.host
                || (!local && !internet)
                || role.is_none()
                || !self.registry()?.controller_media(&device)?
            {
                return Err(denied());
            }
            return self.icq_request(ctx, &device, &p, false).await;
        }
        if method == "playback_sessions" {
            if !self.host || (!local && !internet) {
                return Err(denied());
            }
            return self.relay_sessions(ctx, &device, p, local).await;
        }
        if method == "podcast_state" {
            if !self.host || (role.is_some() && !self.registry()?.controller_media(&device)?) {
                return Err(denied());
            }
            return podcast_state::handle(ctx, &device, &p)
                .await
                .map(|v| metadata::conditional(&p, v));
        }
        if method == "bookshelf" {
            if !self.host
                || (role.is_some() && !self.registry()?.controller_media(&device)?)
                || !matches!(
                    p["op"].as_str(),
                    Some("list" | "detail" | "read" | "progress")
                )
            {
                return Err(denied());
            }
            let mut query = p.clone();
            query["device"] = json!(device);
            let identity = profile_identity(ctx, &device, &p).await?;
            query["profile"] = identity["profile"].clone();
            query["view_profile"] = identity["view_profile"].clone();
            // A legacy Bookshelf cannot handle rated operations. Never let it serve
            // an unrestricted chapter to a profile it knows nothing about.
            query["_limits"] = identity["limits"].clone();
            query["_ratings"] = Value::Null;
            if !identity.is_null() && identity["limits"]["no_profiles"] != true {
                if !identity["limits"].is_object() {
                    return Err(denied());
                }
                query["op"] = json!(format!("rated_{}", p["op"].as_str().ok_or_else(bad)?));
                query["_ratings"] = ok(ctx.ask("library", "book_ratings", json!({})).await)?;
                if !query["_ratings"].is_object() {
                    return Err(denied());
                }
            }
            // Book links open under the recipient's own limits and progress.
            if query["view_profile"] != query["profile"] {
                return Err(denied());
            }
            let hidden = identity["hidden"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            if hidden.contains(&p["id"]) {
                return Err(denied());
            }
            if p["op"] == "progress" {
                query["_device_name"] = json!(self.registry()?.device_name(&device)?);
            }
            if p["op"] == "list" && p["catalog_api"] == 1 {
                use sha2::{Digest, Sha256};
                query["_hidden_hash"] = json!(format!(
                    "{:x}",
                    Sha256::digest(identity["hidden"].to_string())
                ));
            }
            let mut result = ok(ctx.ask("bookshelf", "share", query).await)?;
            if let Some(books) = result["books"].as_array_mut() {
                books.retain(|b| !hidden.contains(&b["id"]))
            }
            return Ok(result);
        }
        if role.is_some() {
            match method {
                "unpair" => return self.manage("revoke", json!({"device":device})),
                "admin_claim" | "admin_unlock" | "admin" => {
                    if !peer.ip().is_loopback() && !discovery::same_lan(peer.ip()) {
                        return Err(denied());
                    }
                    return self.admin_action(ctx, &device, peer.ip(), method, p).await;
                }
                "sync" | "stream" if self.registry()?.controller_media(&device)? => {
                    // Share only the advertised endpoint, never the server settings.
                    if method == "stream" {
                        return stream_for(ctx, p, profile_limits(ctx, &device).await?).await;
                    }
                    let mut page = sync_device(ctx, parse(p)?, &device).await?;
                    if let Some(fields) = page.as_object_mut() {
                        if let Some(remote) = fields.remove("remote")
                            && remote["mode"] == "iroh"
                            && remote["iroh_id"].is_string()
                        {
                            fields.insert("iroh_id".into(), remote["iroh_id"].clone());
                        }
                        fields.insert(
                            "direct_address".into(),
                            json!(transport::direct_address(&config["remote"])),
                        );
                    }
                    return Ok(page);
                }
                "genius_request"
                    if matches!(
                        p["method"].as_str(),
                        Some("queue" | "setup_status" | "learning.status" | "setup" | "upload")
                    ) => {}
                "genius_request"
                    if matches!(p["method"].as_str(), Some("analyze" | "need" | "result"))
                        && (p["params"]["audio"].is_object()
                            || self.registry()?.controller_media(&device)?) => {}
                "genius_request"
                    if p["method"] == "result"
                        && music_upload::owned(ctx, &device, &p["params"]["id"])? => {}
                "has_songs" => {}
                "control" => {}
                _ => return Err(denied()),
            }
        }
        if method == "control" {
            if !local {
                return Err(denied());
            }
            let method = p["method"].as_str().ok_or_else(bad)?;
            let guard = profile_media::Guard::check(
                ctx,
                &device,
                p["engine"].as_str().ok_or_else(bad)?,
                method,
                &p["params"],
            )
            .await?;
            let out = ok(ctx
                .ask(
                    "remote",
                    "apply_control",
                    json!({"ip":peer.ip(),"command":p,"controller":role.is_some()}),
                )
                .await)?;
            return guard.project(ctx, method, out).await;
        }
        if method == "command_next" {
            if !local {
                return Err(denied());
            }
            return Ok(self.commands.next(&device));
        }
        match method {
            "sync" => sync_device(ctx, parse(p)?, &device).await,
            "has_songs" => {
                let ids = p["ids"]
                    .as_array()
                    .filter(|ids| ids.len() <= 2000)
                    .ok_or_else(bad)?;
                if role.is_some() && !self.registry()?.controller_media(&device)? {
                    return Ok(json!(vec![false; ids.len()]));
                }
                let limits = profile_limits(ctx, &device).await?;
                ok(ctx
                    .ask("library", "has_songs", json!({"ids":ids,"_limits":limits}))
                    .await)
            }
            "has_song" => match ctx
                .ask(
                    "library",
                    "song",
                    json!({"id":p["id"],"_limits":profile_limits(ctx,&device).await?}),
                )
                .await
            {
                Outcome::Ok(_) => Ok(json!(true)),
                Outcome::Error(e) if e.code == ErrorCode::NotFound => Ok(json!(false)),
                Outcome::Error(e) => Err(e),
            },
            "stream" => stream_for(ctx, p, profile_limits(ctx, &device).await?).await,
            "genius_request" => {
                let method = p["method"].as_str().ok_or_else(bad)?;
                if method == "setup" {
                    if !local || !self.sessions.contains(&device) {
                        return Err(ApiError::new(
                            ErrorCode::Denied,
                            "Unlock server administration to change Genius settings.",
                        ));
                    }
                    return ok(ctx.ask("genius", "setup", &p["params"]).await);
                }
                if method == "upload" && !p["params"]["audio"].is_object() {
                    if role.is_some() && !self.registry()?.controller_media(&device)? {
                        return Err(denied());
                    }
                    return self.upload(ctx, &device, &p["params"]);
                }
                check_genius_catalog(ctx, &device, method, &p["params"]).await?;
                let req = Request {
                    id: 0,
                    engine: "genius".parse().unwrap(),
                    method: method.into(),
                    params: p["params"].clone(),
                    origin: Origin::LocalUi,
                };
                ok(ctx.paired(device, req).await)
            }
            "devices" | "revoke" | "backups" | "backup_now" => {
                self.admin.check(
                    &ctx.data_dir(),
                    peer.ip(),
                    p["password"].as_str().ok_or_else(denied)?,
                    now(),
                )?;
                self.manage(method, p)
            }
            _ => Err(denied()),
        }
    }
    fn has_household(ctx: &Ctx) -> Result<bool> {
        ctx.data_dir()
            .parent()
            .ok_or_else(failed)?
            .join("remote/household.json")
            .try_exists()
            .map_err(|_| failed())
    }
    async fn refresh_authority(&mut self, ctx: &Ctx, device: &str) -> Result<bool> {
        if Self::has_household(ctx)? {
            self.sessions.remove(device);
            let status = ok(ctx
                .ask(
                    "remote",
                    "profile_dispatch",
                    json!({"method":"admin_authority","device":device,"params":{}}),
                )
                .await)?;
            if status["linked"] == true && status["admin"] == true {
                self.sessions.insert(device.into());
            }
        }
        Ok(self.sessions.contains(device))
    }
    async fn admin_action(
        &mut self,
        ctx: &Ctx,
        device: &str,
        ip: IpAddr,
        m: &str,
        p: Value,
    ) -> Result<Value> {
        match m {
            "admin_claim" => {
                // Once household profiles exist, only the local server may bootstrap admin.
                if ctx
                    .data_dir()
                    .parent()
                    .ok_or_else(failed)?
                    .join("remote/household.json")
                    .try_exists()
                    .map_err(|_| failed())?
                {
                    return Err(denied());
                }
                if ctx
                    .data_dir()
                    .join("admin.phc")
                    .try_exists()
                    .map_err(|_| failed())?
                {
                    return Err(denied());
                }
                access::Guard::set(&ctx.data_dir(), &parse::<Admin>(p)?.password)?;
                self.registry()?.set_role(device, "admin")?;
                self.sessions.insert(device.into());
                return Ok(Value::Null);
            }
            "admin_unlock" => {
                self.admin
                    .check(&ctx.data_dir(), ip, &parse::<Admin>(p)?.password, now())?;
                let name = self.registry()?.device_name(device)?;
                ok(ctx.ask("remote","profile_dispatch",json!({"method":"unlock_pair","device":device,"name":name,"admin":true,"params":{}})).await)?;
                self.sessions.insert(device.into());
                return Ok(Value::Null);
            }
            "admin" => {
                if !self.refresh_authority(ctx, device).await?
                    && (Self::has_household(ctx)?
                        || self.registry()?.controller(device)?.as_deref() != Some("admin"))
                {
                    return Err(denied());
                }
            }
            _ => return Err(denied()),
        }
        let engine = p["engine"].as_str().ok_or_else(bad)?;
        let method = p["method"].as_str().ok_or_else(bad)?;
        let params = p["params"].clone();
        match (engine, method) {
            ("server", "devices" | "revoke" | "backups" | "backup_now") => {
                self.manage(method, params)
            }
            ("core", "settings.get" | "settings.set")
                if !matches!(
                    params["engine"].as_str(),
                    Some("server" | "genius" | "addons")
                ) =>
            {
                ok(ctx.ask(engine, method, params).await)
            }
            (
                "library",
                "folders" | "add_folder" | "remove_folder" | "rescan" | "home" | "set_home",
            )
            | (
                "addons",
                "app_status" | "app_check" | "app_install" | "list" | "enable" | "disable",
            ) => ok(ctx.ask(engine, method, params).await),
            ("downloader", "upload_source" | "inspect_source" | "add_source") => {
                let mut params = params;
                params
                    .as_object_mut()
                    .ok_or_else(bad)?
                    .insert("_device".into(), json!(device));
                ok(ctx.ask(engine, method, params).await)
            }
            ("library", "scan") => ok(ctx.ask(engine, "rescan", params).await),
            // #327: an unlocked admin gets the server's own screens, except host-only actions.
            _ if !web_server::host_only(engine, method, &params) => {
                let request = Request {
                    id: 0,
                    engine: engine.parse().map_err(|_| bad())?,
                    method: method.into(),
                    params,
                    origin: Origin::LocalUi,
                };
                ok(ctx.local_admin(request).await)
            }
            _ => Err(ApiError::new(
                ErrorCode::Denied,
                "Only on the server itself. Open AMP Verse on that computer for this.",
            )),
        }
    }
    fn upload(&self, ctx: &Ctx, device: &str, p: &Value) -> Result<Value> {
        use sha2::{Digest, Sha256};
        let id = p["id"].as_str().ok_or_else(bad)?;
        let hash = p["fields"]["content_hash"]["value"]
            .as_str()
            .ok_or_else(bad)?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let name = format!("{:x}.json", Sha256::digest(format!("{device}/{id}/{hash}")));
        let dir = ctx.data_dir().join("uploads");
        std::fs::create_dir_all(&dir).map_err(|_| failed())?;
        atomic(&dir, &name, &serde_json::to_vec(p).map_err(|_| bad())?)?;
        Ok(json!(true))
    }
    fn manage(&mut self, m: &str, p: Value) -> Result<Value> {
        match m {
            "set_role" => {
                let id = p["device"].as_str().ok_or_else(bad)?;
                self.registry()?
                    .set_role(id, p["role"].as_str().ok_or_else(bad)?)?;
                self.sessions.remove(id);
                if let Some(web) = &self.web {
                    web.revoke(id);
                }
                Ok(Value::Null)
            }
            "devices" => {
                let mut d = self.registry()?.devices();
                if self.web.is_some() {
                    d.as_array_mut()
                        .ok_or_else(failed)?
                        .extend(web_server::browser_devices(
                            &self.profile.join("engines/server"),
                        )?);
                } else if d.is_null() {
                    return Err(failed());
                }
                Ok(d)
            }
            "revoke" => {
                let device = parse::<DeviceId>(p)?.device;
                if device.starts_with("browser:") {
                    web_server::revoke_browser(&self.profile.join("engines/server"), &device)?;
                } else {
                    self.registry()?.revoke(&device)?;
                }
                self.uploads.cancel(&device);
                self.sessions.remove(&device);
                self.commands.revoke(&device);
                if let Some(web) = &self.web {
                    web.revoke(&device);
                }
                Ok(Value::Null)
            }
            "backups" => backup::list(&self.profile),
            "backup_now" => backup::create(&self.profile),
            "restore" => backup::restore(&self.profile, &parse::<Restore>(p)?.backup),
            _ => Err(denied()),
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
            if !matches!(caller, "playlists" | "player") {
                return Err(denied());
            }
            if let Some(peer) = &self.peer {
                let cfg = ctx.settings().get();
                let source = &cfg["dj_source"];
                let key = dj_identity(&peer.certificate, &peer.device);
                if source["peer"] != key {
                    return Err(denied());
                }
                return Ok(json!(dj_identity(
                    &key,
                    source["owner"].as_str().ok_or_else(denied)?
                )));
            }
            if self.host {
                let identity = profile_identity(ctx, "host", &Value::Null).await?;
                return Ok(json!(dj_identity(
                    "host",
                    identity["profile"].as_str().unwrap_or("local")
                )));
            }
            return Ok(json!(dj_identity("unpaired", "local")));
        }
        if m == "dj_sources" {
            if !matches!(r.origin, Origin::LocalUi) {
                return Err(denied());
            }
            if let (Some(owner), Some(key), Some(start), Some(limit)) = (
                p["owner"].as_str(),
                p["id"].as_str(),
                p["offset"].as_u64().filter(|n| *n <= 100000),
                p["limit"].as_u64().filter(|n| (1..=200).contains(n)),
            ) {
                let summaries = self.dj_sources(ctx, &json!({}))?;
                if !summaries
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v["owner"] == owner && v["id"] == key))
                {
                    return Err(denied());
                }
                let (device, id) = key.split_once(':').ok_or_else(bad)?;
                let first = self.playlist_page(ctx, json!({"device":device,"id":id,"from_profile":owner,"offset":0,"limit":200})).await?;
                let end = (start + limit).min(first["total"].as_u64().ok_or_else(failed)?);
                for offset in ((start / 200 * 200).max(200)..end).step_by(200) {
                    self.playlist_page(ctx, json!({"device":device,"id":id,"from_profile":owner,"offset":offset,"limit":200})).await?;
                }
            }
            return self.dj_sources(ctx, &p);
        }
        if m == "icq" {
            if !matches!(r.origin, Origin::LocalUi) {
                return Err(denied());
            }
            if self.host {
                return self.icq_request(ctx, "host", &p, true).await;
            }
            if p["op"] == "m3u" {
                use sha2::{Digest, Sha256};
                let peer = self.peer.as_ref().ok_or_else(denied)?;
                let source = format!("{:x}", Sha256::digest(peer.certificate.as_bytes()));
                let mut result = self.send(ctx, m, p).await?;
                result["source"] = json!(source);
                return Ok(result);
            }
            return self.send(ctx, m, p).await;
        }
        if m == "playback_sessions" {
            if !matches!(r.origin, Origin::LocalUi) {
                return Err(denied());
            }
            return self.playback_sessions(ctx, p).await;
        }
        if m == "podcast_state" {
            if caller != "podcasts"
                && !matches!(&r.origin,Origin::Addon{id} if id.as_str()=="podcasts")
            {
                return Err(denied());
            }
            if self.host {
                return podcast_state::handle(ctx, "host", &p).await;
            }
            if p["local_only"] == true {
                if self.peer.is_none() || self.mirror.scope.is_none() {
                    return Err(denied());
                }
                return self.mirrored(ctx, m, &p).ok_or_else(|| {
                    ApiError::new(ErrorCode::NotFound, "Profile has not synced yet.")
                });
            }
            let writing = p.get("changes").is_some() || p.get("edits").is_some();
            let response = self.send(ctx, m, p).await?;
            if writing {
                self.refresh_metadata(ctx, false);
            }
            return Ok(response);
        }
        if m == "bookshelf" {
            use sha2::{Digest, Sha256};
            let player = caller == "player" && p["op"] == "read";
            if !(player || matches!(&r.origin,Origin::Addon{id} if id.as_str()=="bookshelf")) {
                return Err(denied());
            }
            if self.host && p["op"] == "device_name" {
                return Ok(
                    json!({"name":self.registry()?.device_name(p["device"].as_str().ok_or_else(bad)?)?}),
                );
            }
            // The host already lists its own books locally. It has no second shelf.
            let Some(peer) = self.peer.as_ref().filter(|_| !self.host) else {
                return if p["op"] == "list" {
                    Ok(Value::Null)
                } else {
                    Err(denied())
                };
            };
            let source = format!("{:x}", Sha256::digest(peer.certificate.as_bytes()));
            if p["op"] != "list" && p["source"] != source {
                return Err(denied());
            }
            #[cfg(target_os = "android")]
            if !player
                && p["op"] == "read"
                && p["mobile"] != true
                && MOBILE_VAULT
                    .get()
                    .and_then(|f| f(json!({"wifi":true})))
                    .as_deref()
                    != Some("wifi")
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Connect to Wi-Fi to download books.",
                ));
            }
            let mut response = self.send(ctx, "bookshelf", p.clone()).await?;
            if p["op"] == "list" {
                response["source"] = json!(source);
                response["name"] = json!(
                    ctx.settings().get()["server_name"]
                        .as_str()
                        .unwrap_or("Server")
                );
            }
            return Ok(response);
        }
        #[cfg(not(target_os = "android"))]
        if m == "partner_tick" {
            if caller != "server" || !self.host {
                return Err(denied());
            }
            return partner_mirror::tick(ctx, &mut self.partner_jobs, p, now() * 1000);
        }
        if m == "web_admin" && caller == "server" && self.host {
            let device = p["device"].as_str().ok_or_else(denied)?.to_owned();
            let ip: IpAddr = parse(p["ip"].clone())?;
            if !self.web_unlocked(ctx, &device).await? || !discovery::same_lan(ip) {
                return Err(denied());
            }
            if p["engine"] == "server" && p["method"] == "web_authority" {
                return Ok(json!(true));
            }
            if p["engine"] == "remote"
                && p["method"].as_str().is_some_and(web_server::admin_profile)
            {
                let name = self.registry()?.device_name(&device)?;
                return ok(ctx.ask("remote","profile_dispatch",json!({"method":p["method"],"params":p["params"],"device":device,"ip":ip,"name":name,"local":ip.is_loopback(),"server":!self.desktop && ip.is_loopback(),"admin":true})).await);
            }
            return self.admin_action(ctx, &device, ip, "admin", p).await;
        }
        if m == "device_playlists" && !caller.is_empty() {
            if caller != "playlists" || p["from_profile"].as_str().is_none_or(str::is_empty) {
                return Err(denied());
            }
            if self.host {
                return self.device_playlists(ctx, None, &p).await;
            }
            let mut result = self.playlist_page(ctx, p).await?;
            let peer = self.peer.as_ref().ok_or_else(denied)?;
            use sha2::{Digest, Sha256};
            result["source"] = json!(format!("{:x}", Sha256::digest(peer.certificate.as_bytes())));
            return Ok(result);
        }
        if m == "profile_call" {
            if caller != "remote" {
                return Err(denied());
            }
            if self.host {
                return Ok(
                    json!({"local":true,"server":!self.desktop,"name":discovery::name(ctx)}),
                );
            }
            let peer = self.peer.as_ref().ok_or_else(denied)?;
            if !lan(peer.address.ip()) {
                return Err(denied());
            }
            let cached = self.mirrored(ctx, m, &p);
            if matches!(p["method"].as_str(), Some("profiles" | "share_items"))
                && self.mirror.scope.is_some()
                && (p["params"]["refresh"] == true || cached.is_none())
            {
                return Ok(json!({"reply":self.checkout_summary(ctx, &p, cached).await?}));
            }
            if let Some(reply) = cached {
                return Ok(json!({"reply":reply}));
            }
            let read_only = matches!(
                p["method"].as_str(),
                Some("profiles" | "requests" | "borders" | "share_items" | "share_grants")
            );
            let relink = matches!(
                p["method"].as_str(),
                Some("profile_link" | "profile_unlink" | "profile_create")
            );
            let packet = auth::sign(
                self.key.as_ref().ok_or_else(denied)?,
                &peer.device,
                m,
                p,
                now(),
            );
            let reply = if away_method(&packet) {
                transport::send_paired(ctx, peer, packet).await?
            } else {
                transport::send(peer.address, &peer.certificate, packet).await?
            };
            if relink && reply["pending"] != true && reply["linked"] != false {
                let mut cfg = ctx.settings().get();
                cfg["dj_source"] = Value::Null;
                cfg["catalog_epoch"] = json!(format!("{:032x}", rand::random::<u128>()));
                ctx.settings().set(cfg)?;
                self.attach_catalog(ctx, false);
            } else if !relink && !read_only {
                self.refresh_metadata(ctx, false);
            }
            return Ok(json!({"reply":reply}));
        }
        if m == "incoming" && caller == "server" && self.host {
            let addr: SocketAddr = parse(p["peer"].clone())?;
            if (addr == IROH_PEER) != (p["iroh"] == true) {
                return Err(denied());
            }
            let reply = self.incoming(ctx, addr, &p["packet"]).await;
            let operation = p["packet"]["method"]
                .as_str()
                .filter(|s| {
                    matches!(
                        *s,
                        "sync"
                            | "companion"
                            | "control"
                            | "music_chunk"
                            | "command_next"
                            | "pair_controller"
                            | "pair_finish"
                            | "pair_lan"
                            | "unpair"
                            | "admin"
                            | "admin_claim"
                            | "admin_unlock"
                            | "profile_call"
                            | "admin_status"
                            | "ui_session"
                            | "stream"
                            | "bookshelf"
                            | "playlist_backup"
                            | "device_playlists"
                            | "genius_request"
                            | "key_status"
                            | "shared_keys"
                            | "offer_key"
                            | "has_song"
                            | "has_songs"
                            | "revoke"
                            | "devices"
                            | "backup_now"
                            | "backups"
                    )
                })
                .unwrap_or("unknown");
            if self
                .registry()?
                .record(Connection {
                    time: now(),
                    peer: addr.ip().to_string(),
                    allowed: reply.is_ok(),
                    operation: operation.into(),
                })
                .is_err()
            {
                // The command already ran. Reporting failure could cause a duplicate retry.
                eprintln!("Could not save the server connection record.");
            }
            return reply;
        }
        if !self.host && (m == "stream_read" || m == "auto_catalog") {
            use sha2::{Digest, Sha256};
            let peer = self.peer.as_ref().ok_or_else(denied)?;
            let source = format!("{:x}", Sha256::digest(peer.certificate.as_bytes()));
            if m == "stream_read" {
                if caller != "player" || p["source"] != source {
                    return Err(denied());
                }
                let mut params = json!({"id":p["id"],"offset":p["offset"]});
                if p["playback"] == true {
                    params["playback"] = json!(true);
                    params["bytes"] = p["bytes"].clone();
                    params["variant"] = p["variant"].clone();
                    params["low_bandwidth"] = p["low_bandwidth"].clone();
                    params["accept_opus"] = json!(p["accept_opus"] == true);
                    params["prefetch"] = json!(p["prefetch"] == true);
                }
                let result = self.delivery(ctx, params).await;
                if let Some(scope) = self.mirror.scope.as_deref() {
                    return replay::finish(ctx, scope, &p, result);
                }
                return result;
            }
            if !matches!(r.origin, Origin::LocalUi)
                || (!p["source"].is_null() && p["source"] != source)
            {
                return Err(denied());
            }
            let offset = p["offset"].as_u64().ok_or_else(bad)?;
            let request = self.metadata_handshake(
                ctx,
                json!({"since":0,"catalog_offset":offset,"catalog_revision":p["revision"]}),
            );
            let mut page = tokio::time::timeout(std::time::Duration::from_secs(3), request)
                .await
                .map_err(|_| failed())??["catalog"]
                .take();
            if !page.is_object() {
                return Err(failed());
            }
            page["source"] = json!(source);
            return Ok(page);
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
            use sha2::{Digest, Sha256};
            let peer = self.peer.as_ref().ok_or_else(denied)?;
            let source = format!("{:x}", Sha256::digest(peer.certificate.as_bytes()));
            if m == "catalog_source" {
                if p["with_scope"] == true {
                    let scope = self.mirror.scope.as_deref().ok_or_else(denied)?;
                    return Ok(json!({"source":source,"scope":scope}));
                }
                return Ok(json!(source));
            }
            if p["source"] != source {
                return Err(denied());
            }
            if matches!(m, "upload_song" | "backup_playlists" | "backup_audio") {
                #[cfg(target_os = "android")]
                if MOBILE_VAULT
                    .get()
                    .and_then(|f| f(json!({"wifi":true})))
                    .as_deref()
                    != Some("wifi")
                {
                    return Err(denied());
                }
                if m == "backup_playlists" {
                    return self.send_playlists(ctx).await;
                }
                if m == "backup_audio" {
                    return self.backup_audio(ctx, &p).await;
                }
                return self
                    .upload_checked(
                        ctx,
                        UploadSong {
                            id: p["id"].as_str().ok_or_else(bad)?.to_owned(),
                        },
                        Some(p["sha256"].as_str().ok_or_else(bad)?),
                    )
                    .await;
            }
            if m == "upload_result" {
                let song_id = p["song_id"].as_str().ok_or_else(bad)?;
                let fields = self
                    .send(
                        ctx,
                        "genius_request",
                        json!({"method":"result","params":{"id":song_id}}),
                    )
                    .await?;
                return Ok(json!({"song_id":song_id,"source":source,"fields":fields}));
            }
            if let Some(id) = p["hash_id"].as_str() {
                return self
                    .send(ctx, "stream", json!({"id":id,"sha256":true}))
                    .await;
            }
            let params: Sync = parse(p)?;
            let offset = params.catalog_offset.ok_or_else(bad)?;
            let mut reply=self.metadata_handshake(ctx,json!({"since":0,"catalog_offset":offset,"catalog_revision":params.catalog_revision,"catalog_digest":params.catalog_digest})).await?;
            return Ok(reply["catalog"].take());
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
            if self.peer.is_none() {
                return Err(ApiError::new(
                    ErrorCode::NotFound,
                    "Pair with your AMP Verse PC or server in Remote to analyse songs on this phone.",
                ));
            }
            if m == "genius_request"
                && let Some(source) = p.get("source")
            {
                use sha2::{Digest, Sha256};
                let peer = self.peer.as_ref().ok_or_else(denied)?;
                if source != &json!(format!("{:x}", Sha256::digest(peer.certificate.as_bytes()))) {
                    return Err(denied());
                }
            }
            #[cfg(target_os = "android")]
            if p["method"] == "upload"
                && p["params"]["audio"].is_object()
                && MOBILE_VAULT
                    .get()
                    .and_then(|f| f(json!({"wifi":true})))
                    .as_deref()
                    != Some("wifi")
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Connect to Wi-Fi to send songs for analysis.",
                ));
            }
            return self.send(ctx, m, p).await;
        }
        if !matches!(r.origin, Origin::LocalUi) {
            return Err(denied());
        }
        #[cfg(target_os = "android")]
        if !self.host && matches!(m, "discover" | "resolve_pair_link" | "pair_lan" | "connect") {
            let plugin = MOBILE_VAULT.get().ok_or_else(failed)?;
            request_lan_permission(move || plugin(json!({"lanPermission":true}))).await?;
        }
        match m {
            "jellyfin_status" | "jellyfin_login" | "jellyfin_logout" | "jellyfin_mapping" => {
                self.jellyfin_settings(ctx, m, p).await
            }
            "ui_session" if !self.host => {
                let peer = self.peer.as_ref().ok_or_else(denied)?;
                if !discovery::same_lan(peer.address.ip()) {
                    return Err(denied());
                }
                let packet = auth::sign(
                    self.key.as_ref().ok_or_else(denied)?,
                    &peer.device,
                    m,
                    json!({}),
                    now(),
                );
                let answer = transport::send(peer.address, &peer.certificate, packet).await?;
                web_view::remember(peer.address.ip(), answer)
            }
            "resolve_pair_link" if !self.host => self.cache.resolve(parse(p)?).await,
            "discover" if !self.host => {
                #[cfg(target_os = "android")]
                let lock = MOBILE_VAULT.get().ok_or_else(failed)?;
                #[cfg(target_os = "android")]
                lock(json!({"multicast":true})).ok_or_else(failed)?;
                let answer = self.cache.browse().await;
                #[cfg(target_os = "android")]
                lock(json!({"multicast":false}));
                answer
            }
            "unpair" if !self.host => {
                // Local removal must survive a restart even if the peer is offline.
                let mut s = ctx.settings().get();
                for field in ["peer", "remote", "controller", "admin_set", "server_name"] {
                    s[field] = Value::Null;
                }
                ctx.settings().set(s)?;
                let peer = self.peer.take();
                let key = self.key.take();
                self.media = Default::default();
                self.admin_status = None;
                self.has_acoustid_key = None;
                self.poller = None;
                self.sessions.clear();
                self.attach_catalog(ctx, false);
                let relay_ctx = ctx.clone();
                tokio::spawn(async move {
                    relay_ctx
                        .ask("genius", "relay", json!({"paired":false}))
                        .await;
                });
                let revoked = match (peer, key) {
                    (Some(peer), Some(key)) if lan(peer.address.ip()) => {
                        let packet = auth::sign(&key, &peer.device, m, json!({}), now());
                        matches!(
                            tokio::time::timeout(
                                std::time::Duration::from_secs(2),
                                transport::send(peer.address, &peer.certificate, packet)
                            )
                            .await,
                            Ok(Ok(_))
                        )
                    }
                    _ => false,
                };
                Ok(json!({"revoked":revoked}))
            }
            "control" | "admin" | "admin_unlock" | "admin_claim" if !self.host => {
                let peer = self.peer.as_ref().ok_or_else(denied)?;
                if !lan(peer.address.ip()) {
                    return Err(denied());
                }
                let key = self.key.as_ref().ok_or_else(denied)?;
                // Control credentials must never travel to an away-from-home fallback.
                let packet = auth::sign(key, &peer.device, m, p, now());
                let answer = transport::send(peer.address, &peer.certificate, packet).await?;
                if matches!(m, "admin_unlock" | "admin_claim") {
                    self.admin_status = Some((std::time::Instant::now(), Value::Bool(true)));
                    self.sessions.insert(peer.device.clone());
                    relay(ctx);
                }
                if m != "control" && m != "admin" {
                    self.attach_catalog(ctx, false);
                }
                Ok(answer)
            }
            "renew_access" if !self.host => {
                let challenge = self.send(ctx, "renew_start", json!({})).await?;
                let token = challenge["challenge"]
                    .as_str()
                    .filter(|t| t.len() == 32)
                    .ok_or_else(bad)?;
                let result = self
                    .send(ctx, "renew_finish", json!({"challenge":token}))
                    .await?;
                if result["renewed"] != true {
                    return Err(denied());
                }
                self.admin_status = None;
                let mut cfg = ctx.settings().get();
                cfg["metadata_revoked"] = json!(false);
                ctx.settings().set(cfg)?;
                self.attach_catalog(ctx, false);
                Ok(result)
            }
            "connect" | "pair_lan" => {
                let result = self.connect(ctx, p, m == "pair_lan").await?;
                self.sessions.clear();
                self.poll(ctx)?;
                self.attach_catalog(ctx, false);
                relay(ctx);
                Ok(result)
            }
            "accept_commands" if !self.host => {
                let mut s = ctx.settings().get();
                s["accept_commands"] = json!(p["on"].as_bool().ok_or_else(bad)?);
                ctx.settings().set(s)?;
                self.poll(ctx)?;
                Ok(Value::Null)
            }
            "upload_song" if !self.host => self.upload_song(ctx, parse(p)?).await,
            "device_playlists" if self.host => self.device_playlists(ctx, None, &p).await,
            "device_playlists" => self.send(ctx, m, p).await,
            "uploads" if self.host => music_upload::list(ctx, parse(p)?),
            "delete_upload" if self.host => music_upload::delete(ctx, parse(p)?).await,
            "upload_song" | "uploads" | "delete_upload" => Err(denied()),
            "companion_status" if !cfg!(target_os = "android") => self.companion_status(ctx).await,
            "enable_companion" if self.host => {
                let on = p["on"].as_bool().ok_or_else(bad)?;
                let mut settings = ctx.settings().get();
                settings["companion_enabled"] = json!(on);
                ctx.settings().set(settings)?;
                if !on {
                    self.commands = Default::default();
                }
                Ok(Value::Null)
            }
            "pair_companion" if self.host => self.pair_companion(ctx, p),
            "allow_companion" if self.host => self.allow(ctx, p),
            "sync" if !self.host => {
                let result = self.metadata_handshake(ctx, p).await?;
                let mut config = ctx.settings().get();
                if result.get("remote").is_some() && config["remote"] != result["remote"] {
                    config["remote"] = result["remote"].clone();
                    ctx.settings().set(config)?;
                }
                relay(ctx);
                Ok(result)
            }
            "remote_status" => Ok(
                json!({"name":if self.host{json!(discovery::name(ctx))}else{ctx.settings().get()["server_name"].clone()},"admin_set":self.current_admin_set(ctx).await,"admin":!self.sessions.is_empty()&&!self.host,"has_acoustid_key":self.has_acoustid_key,"host":self.host,"paired":self.peer.is_some(),"remote":ctx.settings().get()["remote"],"address":self.listener.as_ref().map(|l|l.address)}),
            ),
            _ if !self.host => Err(denied()),
            // Keep this out of manage(), which also serves network admin requests.
            "set_desktop_keys" => {
                let grant: Grant = parse(p)?;
                self.registry()?.set_desktop_keys(&grant.device, grant.on)?;
                Ok(Value::Null)
            }
            "set_controller_media" => {
                let grant: Grant = parse(p)?;
                self.registry()?
                    .set_controller_media(&grant.device, grant.on)?;
                Ok(Value::Null)
            }
            "web_status" | "web_pair_code" if self.host => {
                if !self.web_enabled(ctx) {
                    return Err(denied());
                }
                self.ensure_gateway(ctx).await?;
                let gateway = self.web.as_ref().ok_or_else(failed)?;
                if m == "web_pair_code" {
                    return gateway.pair_code();
                }
                let mut address = self.listener.as_ref().ok_or_else(failed)?.address;
                address.set_port(18793);
                let mut setup = address;
                setup.set_port(18794);
                Ok(
                    json!({"running":true,"url":format!("https://{address}/"),"setup":format!("http://{setup}/"),"fingerprint":transport::fingerprint(gateway.root_cert())?}),
                )
            }
            "genius_ratings" => {
                if let Some(value) = p.get("enabled") {
                    let enabled = value.as_bool().ok_or_else(bad)?;
                    let mut cfg = ctx.settings().get();
                    cfg["genius_ratings"] = json!(enabled);
                    ctx.settings().set(cfg)?;
                    self.advisories.set(ctx, enabled);
                }
                Ok(self.advisories.status())
            }
            "launcher_status" => self.launcher_status(ctx).await,
            "set_launcher" => self.set_launcher(ctx, p).await,
            #[cfg(not(target_os = "android"))]
            "partners" | "partner_invite" | "partner_connect" | "partner_unpair"
            | "partner_set" | "partner_playlists" | "partner_folders" | "copy_estimate"
            | "playlist_targets" | "send_playlist" | "access_requests" | "access_answer"
            | "access_ask" | "partner_catalog" | "copy" | "jobs" | "job_control" | "copy_pause"
            | "copy_resume" | "copy_cancel" => self.partner_local(ctx, m, p).await,
            "device_invite" => Err(ApiError::new(
                ErrorCode::NotImplemented,
                "Device invitation links need a reachable server address.",
            )),
            "pair_start" => self.invite(ctx, p["controller"] == true).await,
            "pair_finish" => self.finish(p),
            "set_lan" => {
                let on = p["on"].as_bool().ok_or_else(bad)?;
                let mut config = ctx.settings().get();
                config["lan"] = json!(on);
                ctx.settings().set(config)?;
                self.advertisement = None;
                self.web = None;
                self.listener = None;
                if on {
                    self.listen(ctx).await?;
                }
                Ok(Value::Null)
            }
            "admin_claim" => {
                if ctx
                    .data_dir()
                    .join(PASSWORD_FILE)
                    .try_exists()
                    .map_err(|_| failed())?
                {
                    return Err(denied());
                }
                access::Guard::set(&ctx.data_dir(), &parse::<Admin>(p)?.password)?;
                Ok(Value::Null)
            }
            "set_admin" => {
                access::Guard::set(&ctx.data_dir(), &parse::<Admin>(p)?.password)?;
                Ok(Value::Null)
            }
            "set_remote" => {
                let mode = parse::<Remote>(p)?;
                if !matches!(
                    mode.mode.as_str(),
                    "off" | "direct" | "manual" | "tailscale" | "tunnel" | "iroh"
                ) {
                    return Err(bad());
                }
                let address = mode.settings["address"].as_str().unwrap_or("");
                if address.len() > 255
                    || !address
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
                {
                    return Err(bad());
                }
                let mut config = ctx.settings().get();
                config["remote"] = json!({"mode":mode.mode,"address":address});
                ctx.settings().set(config)?;
                self.restart_iroh(ctx);
                Ok(Value::Null)
            }
            "sync" => sync_page(ctx, parse(p)?).await,
            "connection_log" => {
                let limit = parse::<Log>(p)?.limit;
                Ok(json!(match &self.auth {
                    Some(auth) => auth.history(limit)?,
                    None => Vec::new(),
                }))
            }
            _ => self.manage(m, p),
        }
    }
}
async fn sync_page(ctx: &Ctx, params: Sync) -> Result<Value> {
    sync_for(ctx, params, Value::Null).await
}
fn dj_identity(source: &str, owner: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(json!([source, owner]).to_string()))
}
async fn sync_device(ctx: &Ctx, params: Sync, device: &str) -> Result<Value> {
    let identity = profile_identity(ctx, device, &Value::Null).await?;
    let first = params.catalog_offset.unwrap_or(0) == 0;
    let manual = params.catalog_offset.is_none();
    let (page, sources) = tokio::join!(
        sync_for(ctx, params, identity["limits"].clone()),
        metadata::export_sources(ctx, first, manual)
    );
    let mut page = page?;
    if let Some(sources) = sources {
        page["downloader_sources"] = sources;
    }
    page["metadata_policy"] = json!(dj_identity(
        device,
        &json!([identity["profile"], identity["limits"]]).to_string()
    ));
    page["dj_owner"] = json!(dj_identity(
        device,
        identity["profile"].as_str().unwrap_or("unlinked")
    ));
    Ok(page)
}
async fn sync_for(ctx: &Ctx, params: Sync, limits: Value) -> Result<Value> {
    let mut result =
        json!({"since":params.since,"time":now(),"remote":ctx.settings().get()["remote"]});
    if result["remote"]["mode"] == "iroh" {
        result["remote"]["iroh_id"] = json!(transport::iroh_link::local_id(ctx));
    }
    if let Some(offset) = params.catalog_offset {
        // Keep a typed allowlist at the network boundary too.
        let mut query = json!({"offset":offset,"revision":params.catalog_revision,"digest":params.catalog_digest});
        if !limits.is_null() {
            query["_limits"] = limits;
        }
        let rows = ok(ctx.ask("library", "share_catalog", query).await)?;
        let page: CatalogPage = serde_json::from_value(rows).map_err(|_| failed())?;
        result["catalog"] = json!(page);
    }
    Ok(result)
}

fn relay(ctx: &Ctx) {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        ctx.ask("genius", "relay", json!({"paired":true})).await;
    });
}
async fn stream(ctx: &Ctx, p: Value) -> Result<Value> {
    stream_for(ctx, p, Value::Null).await
}
async fn stream_for(ctx: &Ctx, p: Value, limits: Value) -> Result<Value> {
    let id = p["id"].as_str().ok_or_else(bad)?;
    let mut song = ok(ctx
        .ask(
            "library",
            "song",
            json!({"id":id,"_limits":limits,"_stream":true}),
        )
        .await)?;
    let limit = p["bytes"].as_u64().unwrap_or(262144).clamp(16384, 262144);
    if p["playback"] != true || p["sha256"] == true {
        return stream_song(song, p, limit).await;
    }
    let offset = p["offset"].as_u64().ok_or_else(bad)?;
    song["variant"] = if offset != 0 && p["variant"].is_null() {
        json!("original")
    } else {
        p["variant"].clone()
    };
    song["low_bandwidth"] = json!(p["low_bandwidth"] == true);
    song["accept_opus"] = json!(p["accept_opus"] == true);
    song["prefetch"] = json!(p["prefetch"] == true);
    if p["jellyfin"] == true
        && let Some(ticket) = jellyfin::ticket(&ctx.settings().get()["jellyfin"], &song, offset)
    {
        return Ok(ticket);
    }
    let mut selected = stream_variant::select(ctx, song).await?;
    let variant = selected["variant"].take();
    let mut reply = if variant == "original" && !cfg!(target_os = "android") {
        let dir = ctx.data_dir().join("cache/music");
        tokio::task::spawn_blocking(move || {
            let path = PathBuf::from(selected["path"].as_str().ok_or_else(failed)?);
            let mut file = std::fs::File::open(&path).map_err(|_| failed())?;
            let len = file.metadata().map_err(|_| failed())?.len();
            let mut data = vec![0; len.checked_sub(offset).ok_or_else(bad)?.min(limit) as usize];
            amp_media_cache::read(
                &dir,
                amp_media_cache::Media::Music,
                &path,
                &mut file,
                offset,
                &mut data,
            )
            .map_err(|_| failed())?;
            Ok::<_, ApiError>(json!({"data":STANDARD.encode(data),"offset":offset,"length":len}))
        })
        .await
        .map_err(|_| failed())??
    } else {
        stream_song(selected, p, limit).await?
    };
    reply["variant"] = variant;
    Ok(reply)
}
async fn stream_song(song: Value, p: Value, limit: u64) -> Result<Value> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut file = tokio::fs::File::open(song["path"].as_str().ok_or_else(failed)?)
        .await
        .map_err(|_| failed())?;
    if p["sha256"] == true {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let mut block = vec![0; 64 * 1024];
        loop {
            let n = file.read(&mut block).await.map_err(|_| failed())?;
            if n == 0 {
                break;
            }
            hash.update(&block[..n]);
        }
        return Ok(json!(format!("{:x}", hash.finalize())));
    }
    let offset = p["offset"].as_u64().ok_or_else(bad)?;
    let len = file.metadata().await.map_err(|_| failed())?.len();
    if offset > len {
        return Err(bad());
    }
    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(|_| failed())?;
    let mut data = vec![0; ((len - offset).min(limit)) as usize];
    file.read_exact(&mut data).await.map_err(|_| failed())?;
    Ok(json!({"data":STANDARD.encode(data),"offset":offset,"length":len}))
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
                if m == "device_playlists" {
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
            self.host_lists.start(ctx.clone());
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
        self.catalog_generation = std::sync::Arc::new(());
        self.internet = None;
        self.jellyfin = None;
        self.mirror = Default::default();
        self.media = Default::default();
        #[cfg(not(target_os = "android"))]
        {
            self.partner_poll = None;
            self.partner_timer = None;
            self.partner_jobs = Default::default();
        }
        self.uploads = Default::default();
        self.poller = None;
        self.advertisement = None;
        self.sessions.clear();
        self.web = None;
        self.listener = None;
        self.advisories = Default::default();
        self.host_lists = Default::default();
        self.playback = Default::default();
        self.key = None
    }
}
async fn profile_identity(ctx: &Ctx, device: &str, p: &Value) -> Result<Value> {
    match ctx
        .ask(
            "remote",
            "profile_dispatch",
            json!({"method":"identity","device":device,"params":{"as_profile":p["as_profile"]}}),
        )
        .await
    {
        Outcome::Error(e) if e.code == ErrorCode::NotInstalled && p["as_profile"].is_null() => {
            if ctx
                .data_dir()
                .parent()
                .ok_or_else(failed)?
                .join("remote/household.json")
                .try_exists()
                .map_err(|_| failed())?
            {
                return Err(denied());
            }
            Ok(Value::Null)
        }
        other => ok(other),
    }
}
async fn check_genius_catalog(ctx: &Ctx, device: &str, method: &str, params: &Value) -> Result<()> {
    // Temporary input is keyed to this authenticated device in Genius. Permanent
    // upload receipts also remain readable by their uploader while being filed.
    if params["audio"].is_object() || !matches!(method, "result" | "need" | "analyze") {
        return Ok(());
    }
    let ids = if method == "result" {
        std::slice::from_ref(&params["id"])
    } else {
        params["ids"]
            .as_array()
            .filter(|ids| ids.len() <= 50_000)
            .ok_or_else(bad)?
            .as_slice()
    };
    let limits = profile_limits(ctx, device).await?;
    for chunk in ids.chunks(2000) {
        let visible = ok(ctx
            .ask(
                "library",
                "has_songs",
                json!({"ids":chunk,"_limits":limits}),
            )
            .await)?;
        if visible
            .as_array()
            .is_some_and(|rows| rows.len() == chunk.len() && rows.iter().all(|v| v == true))
        {
            continue;
        }
        if method != "result" || !music_upload::owned(ctx, device, &params["id"])? {
            return Err(denied());
        }
    }
    Ok(())
}

async fn profile_limits(ctx: &Ctx, device: &str) -> Result<Value> {
    Ok(profile_identity(ctx, device, &Value::Null).await?["limits"].clone())
}
#[cfg(test)]
mod tests;
