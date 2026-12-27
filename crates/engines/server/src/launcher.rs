//! The local server host owns the OS controls and the loopback web socket.
use super::*;
use std::{
    net::{Ipv4Addr, TcpListener},
    sync::OnceLock,
};

pub trait LauncherHost: Send + std::marker::Sync {
    fn snapshot(&self) -> Value;
    fn open_desktop_launcher(&self) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    fn close_desktop_launcher(&self) {}
    fn web_events(&self) -> Option<tokio::sync::broadcast::Receiver<Announcement>> {
        None
    }
    fn web_asset(&self, _path: &str) -> Option<(String, Vec<u8>)> {
        None
    }
    fn startup(&self, set: Option<bool>) -> std::io::Result<bool>;
    fn replace(&self, listener: TcpListener);
}
static HOST: OnceLock<std::sync::Arc<dyn LauncherHost>> = OnceLock::new();
pub(super) fn web_events() -> Option<tokio::sync::broadcast::Receiver<Announcement>> {
    HOST.get()?.web_events()
}
pub(super) fn web_asset(path: &str) -> Option<(String, Vec<u8>)> {
    HOST.get()?.web_asset(path)
}
pub(super) fn has_web_assets() -> bool {
    web_asset("index.html").is_some()
}
pub(super) fn open_desktop() -> Result<Value> {
    HOST.get()
        .ok_or_else(failed)?
        .open_desktop_launcher()
        .map_err(|_| {
            ApiError::new(
                ErrorCode::Failed,
                "Could not open the desktop server launcher.",
            )
        })?;
    Ok(Value::Null)
}
pub(super) fn close_desktop() {
    if let Some(host) = HOST.get() {
        host.close_desktop_launcher();
    }
}

pub fn register_launcher(host: std::sync::Arc<dyn LauncherHost>) {
    let _ = HOST.set(host);
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    start_with_os: Option<bool>,
    lan_enabled: Option<bool>,
    require_lan_code: Option<bool>,
    trusted_vpn: Option<String>,
    away_days: Option<u64>,
    internet_enabled: Option<bool>,
    port: Option<u16>,
    name: Option<String>,
}

// An existing manual endpoint must be disabled explicitly in its own settings.
fn internet_enabled(cfg: &Value) -> Option<bool> {
    match &cfg["remote"]["mode"] {
        Value::Null => Some(false),
        mode if mode == "off" => Some(false),
        mode if mode == "iroh" => Some(true),
        _ => None,
    }
}

fn set_internet(cfg: &mut Value, on: bool) -> Result<bool> {
    let current = internet_enabled(cfg).ok_or_else(|| {
        ApiError::new(
            ErrorCode::BadParams,
            "Turn off the other remote connection in Settings first.",
        )
    })?;
    if current == on {
        return Ok(false);
    }
    cfg["remote"] = json!({"mode":if on{"iroh"}else{"off"},"address":""});
    Ok(true)
}

fn port(settings: &Value) -> u16 {
    settings["launcher_port"]
        .as_u64()
        .and_then(|p| p.try_into().ok())
        .filter(|p| *p >= 1024)
        .unwrap_or(18790)
}

fn links(name: &str, address: SocketAddr, certificate: &str) -> Result<[Value; 3]> {
    let fp = transport::fingerprint(certificate)?;
    let slug = super::pair_link::slug(name);
    Ok([
        json!({"label":"By name","url":format!("ampverse://{slug}?fp={fp}")}),
        json!({"label":"On your network","url":format!("ampverse://{address}?fp={fp}")}),
        json!({"label":"On your network","url":format!("ampverse://amp-{}.local:{}?fp={fp}",&fp[..16],address.port())}),
    ])
}

impl Server {
    pub(super) async fn launcher_status(&mut self, ctx: &Ctx) -> Result<Value> {
        let cfg = ctx.settings().get();
        let port = port(&cfg);
        let enabled = cfg["lan"] == true;
        let server_name = discovery::name(ctx);
        let mut addresses =
            vec![json!({"label":"On this PC","url":format!("http://127.0.0.1:{port}/")})];
        if self.desktop {
            addresses.clear();
        }
        // Only advertise the authenticated pairing transport. The admin UI is loopback-only.
        if enabled
            && let Some(listener) = &self.listener
            && discovery::same_lan(listener.address.ip())
        {
            addresses.extend(links(
                &server_name,
                listener.address,
                &listener.certificate,
            )?);
        }
        let host = HOST.get();
        let snapshot = host.map(|h| h.snapshot()).unwrap_or_default();
        // The desktop shares its live library; it has no separate tray counter.
        let songs = if self.desktop {
            match tokio::time::timeout(
                std::time::Duration::from_secs(2),
                ctx.ask("library", "stats", json!({})),
            )
            .await
            {
                Ok(Outcome::Ok(v)) => v["songs"].as_u64(),
                _ => self.launcher_previous["songs"].as_u64(),
            }
        } else {
            snapshot["songs"].as_u64()
        };
        let startup = host.is_some_and(|h| h.startup(None).unwrap_or(false));
        let devices = self.registry()?.devices();
        let count = active(&devices, now());
        let mut status = json!({
          "state":"running","message":null,"version":snapshot["version"].as_str().unwrap_or(env!("CARGO_PKG_VERSION")),
          "vpn_candidate":self.vpn_candidate.filter(|(seen,_)| seen.elapsed().as_secs() < 120).map(|(_,ip)| ip),
          "internet_enabled":internet_enabled(&cfg),
          "songs":songs.unwrap_or_default(),"devices":count,"addresses":addresses,
          "server_name":server_name,"lan_enabled":enabled,"away_days":auth::away_days(&cfg),"trusted_vpn":cfg["trusted_vpn"].as_str().unwrap_or(""),"require_lan_code":cfg["require_lan_code"]==true,"port":port,"start_with_os":startup,
          "update":{"available":snapshot["update"].is_string(),"version":snapshot["update"]},
        });
        if self.launcher_previous != status {
            self.launcher_previous = status.clone();
            ctx.announce("server.launcher", status.clone());
        }
        status["uptime_s"] = json!(self.boot.map_or(0, |t| t.elapsed().as_secs()));
        Ok(status)
    }
    pub(super) async fn set_launcher(&mut self, ctx: &Ctx, p: Value) -> Result<Value> {
        let change: Patch = parse(p)?;
        let before = ctx.settings().get();
        let mut cfg = before.clone();
        let restart_internet = match change.internet_enabled {
            Some(_) if !self.host || cfg!(target_os = "android") => return Err(denied()),
            Some(on) => set_internet(&mut cfg, on)?,
            None => false,
        };
        if let Some(days) = change.away_days {
            if days > 365 {
                return Err(ApiError::new(
                    ErrorCode::BadParams,
                    "Choose 1–365 days or turn the deadline off.",
                ));
            }
            cfg["away_days"] = json!(days);
        }
        if let Some(cidr) = change.trusted_vpn {
            let cidr = cidr.trim();
            if !cidr.is_empty() && discovery::vpn_network(cidr).is_none() {
                return Err(ApiError::new(
                    ErrorCode::BadParams,
                    "Enter the private IPv4 VPN network in CIDR format, or leave it empty.",
                ));
            }
            cfg["trusted_vpn"] = json!(cidr);
        }
        if let Some(on) = change.require_lan_code {
            cfg["require_lan_code"] = json!(on);
        }
        let mut pending = None;
        if let Some(name) = change.name {
            let name = name.trim();
            if !(1..=40).contains(&name.chars().count()) || name.chars().any(char::is_control) {
                return Err(bad());
            }
            cfg["name"] = json!(name);
        }
        let renamed = cfg["name"] != before["name"] && cfg["lan"] == true;
        if self.desktop && change.port.is_some() {
            return Err(bad());
        }
        if let Some(next) = change.port {
            if next < 1024 {
                return Err(bad());
            }
            if port(&cfg) != next {
                let host = HOST.get().ok_or_else(failed)?;
                let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, next)).map_err(|_| {
                    ApiError::new(
                        ErrorCode::Busy,
                        "That port is unavailable. Choose another port.",
                    )
                })?;
                listener.set_nonblocking(true).map_err(|_| failed())?;
                cfg["launcher_port"] = json!(next);
                pending = Some((host, listener));
            }
        }
        let mut startup = None;
        if let Some(on) = change.start_with_os {
            let host = HOST.get().ok_or_else(failed)?;
            let old = host.startup(None).map_err(|_| failed())?;
            host.startup(Some(on)).map_err(|_| {
                ApiError::new(
                    ErrorCode::Failed,
                    "Could not change startup for this account.",
                )
            })?;
            startup = Some((host, old));
        }
        let lan_changed = change
            .lan_enabled
            .is_some_and(|on| on != (before["lan"] == true));
        if let Some(on) = change.lan_enabled {
            cfg["lan"] = json!(on);
        }
        let apply = async {
            ctx.settings().set(cfg)?;
            if lan_changed && change.lan_enabled == Some(true) {
                self.advertisement = None;
                self.web = None;
                self.listener = None;
                self.listen(ctx).await?;
            } else if change.lan_enabled == Some(false) {
                self.advertisement = None;
                self.web = None;
                self.listener = None;
            } else if renamed
                && let (Some(ad), Some(listener)) = (&self.advertisement, &self.listener)
            {
                ad.refresh(ctx, listener.address, &listener.certificate)?;
            }
            Ok::<(), ApiError>(())
        }
        .await;
        if let Err(e) = apply {
            let _ = ctx.settings().set(before);
            if let Some((host, old)) = startup {
                let _ = host.startup(Some(old));
            }
            return Err(e);
        }
        if let Some((host, listener)) = pending {
            host.replace(listener)
        }
        #[cfg(not(target_os = "android"))]
        if restart_internet {
            self.restart_iroh(ctx);
        }
        #[cfg(target_os = "android")]
        let _ = restart_internet;
        self.launcher_status(ctx).await
    }
}

fn active(devices: &Value, now: u64) -> usize {
    devices
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| {
            d["revoked"] == false
                && d["last_seen"]
                    .as_u64()
                    .is_some_and(|seen| now.saturating_sub(seen) < 60)
        })
        .count()
}

#[test]
fn internet_is_opt_in_and_never_overwrites_other_modes() {
    let mut cfg = json!({"away_days":7,"lan":false});
    assert_eq!(internet_enabled(&cfg), Some(false));
    assert!(set_internet(&mut cfg, true).unwrap());
    assert_eq!(cfg["remote"], json!({"mode":"iroh","address":""}));
    assert_eq!(internet_enabled(&cfg), Some(true));
    assert!(!set_internet(&mut cfg, true).unwrap());
    assert!(set_internet(&mut cfg, false).unwrap());
    assert_eq!(
        cfg,
        json!({"away_days":7,"lan":false,"remote":{"mode":"off","address":""}})
    );
    for mode in ["direct", "manual", "tailscale", "tunnel", "unknown"] {
        let mut cfg = json!({"remote":{"mode":mode,"address":"example.invalid"}});
        let old = cfg.clone();
        assert_eq!(internet_enabled(&cfg), None);
        assert!(set_internet(&mut cfg, true).is_err());
        assert!(set_internet(&mut cfg, false).is_err());
        assert_eq!(cfg, old);
    }
    assert!(web_server::host_only(
        "server",
        "set_launcher",
        &json!({"internet_enabled":true})
    ));
}

#[test]
fn launcher_links_pin_the_entire_certificate() {
    let cert = STANDARD.encode(b"fixture");
    let expected = transport::fingerprint(&cert).unwrap();
    let address = "[fd00::1]:18791".parse().unwrap();
    let urls = links("Pedro's PC", address, &cert).unwrap();
    assert_eq!(urls[0]["label"], "By name");
    assert_eq!(
        urls[0]["url"],
        format!("ampverse://pedros-pc?fp={expected}")
    );
    for row in urls {
        let data = crate::parse_pair_link(row["url"].as_str().unwrap()).unwrap();
        let link: crate::pair_link::Link = serde_json::from_value(data).unwrap();
        assert_eq!(link.fp.as_deref(), Some(expected.as_str()));
        assert!(link.matches("Pedro's PC", address, &expected));
    }
}

#[test]
fn status_excludes_revoked_and_idle_connections() {
    assert_eq!(
        active(
            &json!([{"revoked":true,"last_seen":91},{"revoked":false,"last_seen":99},{"revoked":false,"last_seen":40}]),
            100
        ),
        1
    );
    assert_eq!(port(&json!({"launcher_port":65536})), 18790);
}
