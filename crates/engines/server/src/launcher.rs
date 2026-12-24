//! The local server host owns the OS controls and the loopback web socket.
use super::*;
use std::{
    net::{Ipv4Addr, TcpListener},
    sync::OnceLock,
};

pub trait LauncherHost: Send + std::marker::Sync {
    fn snapshot(&self) -> Value;
    fn startup(&self, set: Option<bool>) -> std::io::Result<bool>;
    fn replace(&self, listener: TcpListener);
}
static HOST: OnceLock<std::sync::Arc<dyn LauncherHost>> = OnceLock::new();
pub fn register_launcher(host: std::sync::Arc<dyn LauncherHost>) {
    let _ = HOST.set(host);
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    start_with_os: Option<bool>,
    lan_enabled: Option<bool>,
    port: Option<u16>,
}

fn port(settings: &Value) -> u16 {
    settings["launcher_port"]
        .as_u64()
        .and_then(|p| p.try_into().ok())
        .filter(|p| *p >= 1024)
        .unwrap_or(18790)
}

impl Server {
    pub(super) fn launcher_status(&mut self, ctx: &Ctx) -> Result<Value> {
        let cfg = ctx.settings().get();
        let port = port(&cfg);
        let enabled = cfg["lan"] == true;
        let mut addresses =
            vec![json!({"label":"On this PC","url":format!("http://127.0.0.1:{port}/")})];
        // Only advertise the authenticated pairing transport. The admin UI is loopback-only.
        if enabled
            && let Some(listener) = &self.listener
            && discovery::same_lan(listener.address.ip())
        {
            let fp = transport::fingerprint(&listener.certificate)?;
            addresses.push(
                json!({"label":"On your network","url":format!("ampverse://{}",listener.address)}),
            );
            addresses.push(json!({"label":"On your network","url":format!("ampverse://amp-{}.local:{}",&fp[..16],listener.address.port())}));
        }
        let host = HOST.get();
        let snapshot = host.map(|h| h.snapshot()).unwrap_or_default();
        let startup = host.is_some_and(|h| h.startup(None).unwrap_or(false));
        let devices = self.registry()?.devices();
        let count = active(&devices, now());
        let mut status = json!({
          "state":"running","message":null,"version":snapshot["version"].as_str().unwrap_or(env!("CARGO_PKG_VERSION")),
          "songs":snapshot["songs"].as_u64().unwrap_or_default(),"devices":count,"addresses":addresses,
          "lan_enabled":enabled,"port":port,"start_with_os":startup,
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
        let mut pending = None;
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
                self.listener = None;
                self.listen(ctx).await?;
            } else if change.lan_enabled == Some(false) {
                self.advertisement = None;
                self.listener = None;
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
        self.launcher_status(ctx)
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
