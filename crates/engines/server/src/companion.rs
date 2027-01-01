use super::*;
use tokio::task::JoinHandle;
pub(super) struct Poll(pub(super) JoinHandle<()>);
impl Drop for Poll {
    fn drop(&mut self) {
        self.0.abort()
    }
}
fn enabled(settings: &Value) -> bool {
    settings["companion_enabled"].as_bool().unwrap_or_else(|| {
        settings["companion"]
            .as_object()
            .is_some_and(|grants| grants.values().any(|on| on == true))
    })
}
impl Server {
    pub(super) async fn companion_status(&mut self, ctx: &Ctx) -> Result<Value> {
        let settings = ctx.settings().get();
        if !self.host {
            let peer = self.peer.as_ref().ok_or_else(denied)?;
            return Ok(json!({"host":false, "device":peer.device,
                "accept":settings["accept_commands"] == true}));
        }
        let devices = self.registry()?.devices();
        let mut controllers = Vec::new();
        for row in devices.as_array().ok_or_else(failed)? {
            let device = row["id"].as_str().ok_or_else(failed)?;
            if row["revoked"] == false
                && let Some(on) = settings["companion"].get(device).and_then(Value::as_bool)
            {
                controllers.push(json!({"device":device,"on":on}));
            }
        }
        if !enabled(&settings) {
            return Ok(json!({"host":true,"enabled":false,"controllers":controllers}));
        }
        let listener = self.listen(ctx).await?;
        Ok(json!({"host":true,"enabled":true,"controllers":controllers,
            "endpoint":format!("wss://{}/api",listener.address),
            "certificate":listener.certificate,"local":listener.address.ip().is_loopback()}))
    }

    pub(super) fn pair_companion(&mut self, ctx: &Ctx, p: Value) -> Result<Value> {
        if !enabled(&ctx.settings().get()) {
            return Err(denied());
        }
        let key = p["device_key"].as_str().ok_or_else(bad)?;
        let id = auth::public_id(key)?;
        if self
            .registry()?
            .devices()
            .as_array()
            .ok_or_else(failed)?
            .iter()
            .any(|row| row["id"] == id)
        {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "This key was already paired or revoked. Use a dedicated Companion key.",
            ));
        }
        // Persist the restriction before registration so even a crash cannot create a regular client.
        let mut settings = ctx.settings().get();
        settings["companion"][&id] = json!(true);
        ctx.settings().set(settings)?;
        self.registry()?.register(key, None, now())?;
        Ok(json!({"device":id}))
    }

    pub(super) fn allow(&mut self, ctx: &Ctx, p: Value) -> Result<Value> {
        let Grant { device, on } = parse(p)?;
        self.active(&device)?;
        self.commands.revoke(&device);
        let mut s = ctx.settings().get();
        s["companion"][&device] = json!(on);
        ctx.settings().set(s)?;
        Ok(Value::Null)
    }
    fn active(&mut self, device: &str) -> Result<()> {
        if self.registry()?.devices().as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| row["id"] == device && row["revoked"] == false)
        }) {
            Ok(())
        } else {
            Err(denied())
        }
    }
    pub(super) async fn action(&mut self, ctx: &Ctx, p: Value) -> Result<Value> {
        let Envelope::Request(req) = parse(p)? else {
            return Err(bad());
        };
        if req.engine.as_str() == "server" && req.method == "command" {
            let target = req.params["device"].as_str().ok_or_else(bad)?;
            self.active(target)?;
            if ctx.settings().get()["companion"].get(target).is_some() {
                return Err(denied());
            }
            let command = Request {
                id: req.id,
                engine: parse(req.params["engine"].clone())?,
                method: parse(req.params["method"].clone())?,
                params: req.params["params"].clone(),
                origin: Origin::Companion,
            };
            if !commands::allowed(&command) {
                return Err(denied());
            }
            return self.commands.enqueue(target, command);
        }
        if !commands::allowed(&req) {
            return Err(denied());
        }
        ok(ctx.companion(req).await)
    }
    pub(super) fn poll(&mut self, ctx: &Ctx) -> Result<()> {
        self.poller = None;
        self.reconnect = None;
        self.handshake_ok = false;
        // Independent of playback-control permissions. Restored credentials are
        // sufficient; retry when the network comes back, never enroll again.
        if !self.host && self.peer.is_some() && self.key.is_some() {
            let c = ctx.clone();
            self.reconnect = Some(Poll(tokio::spawn(async move {
                loop {
                    let reply = c.ask("server", "renew_access", json!({})).await;
                    let delay = if matches!(reply, Outcome::Ok(_)) {
                        60
                    } else {
                        10
                    };
                    tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                }
            })));
        }
        if self.host || ctx.settings().get()["accept_commands"] != true {
            return Ok(());
        }
        let Some(peer) = self.peer.clone() else {
            return Ok(());
        };
        let key = self.key.clone().ok_or_else(denied)?;
        let ctx = ctx.clone();
        self.poller = Some(Poll(tokio::spawn(async move {
            loop {
                let signed = auth::sign(&key, &peer.device, "command_next", json!({}), now());
                let delay = match transport::send(peer.address, &peer.certificate, signed).await {
                    Ok(v) => {
                        if let Ok(req) = parse::<Request>(v)
                            && commands::allowed(&req)
                        {
                            let id = req.id;
                            let authorized = matches!(ctx.companion(req).await, Outcome::Ok(_));
                            ctx.announce("server.command", json!({"id":id,"ok":authorized}));
                        }
                        1
                    }
                    Err(_) => 10,
                };
                tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
            }
        })));
        Ok(())
    }
}
