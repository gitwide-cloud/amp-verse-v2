use super::*;
use tokio::task::JoinHandle;
pub(super) struct Poll(JoinHandle<()>);
impl Drop for Poll {
    fn drop(&mut self) {
        self.0.abort()
    }
}
impl Server {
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
