//! Key exchange is distinct from sync. Both directions use signed LAN requests
//! over the original pinned connection, never the remote address or a URL.
use super::*;
impl Server {
    pub(super) async fn server_key_status(&mut self, ctx: &Ctx) -> Option<bool> {
        self.has_acoustid_key = ok(ctx
            .ask("genius", "key_exchange", json!({"op":"key_status"}))
            .await)
        .ok()
        .and_then(|v| v["has_acoustid_key"].as_bool());
        self.has_acoustid_key
    }
    pub(super) async fn desktop_exchange(
        &mut self,
        ctx: &Ctx,
        device: &str,
        method: &str,
        p: Value,
    ) -> Result<Value> {
        if method == "key_status" {
            self.registry()?.note_desktop(device)?;
        }
        let grant = self.registry()?.desktop_keys(device)?;
        let unlocked = self.sessions.contains(device);
        if method != "key_status" && (!grant || method == "offer_key" && !unlocked) {
            return Err(denied());
        }
        let mut args = json!({"op":method,"name":discovery::name(ctx)});
        if method == "offer_key" {
            args["acoustid"] = p["acoustid"].clone();
            args["from"] = self
                .registry()?
                .devices()
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["id"] == device))
                .and_then(|r| r["name"].as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Paired desktop")
                .into();
        }
        let mut reply = ok(ctx.ask("genius", "key_exchange", args).await)?;
        if method == "key_status" {
            reply["granted"] = json!(grant);
            reply["admin"] = json!(unlocked);
            self.has_acoustid_key = reply["has_acoustid_key"].as_bool();
        }
        Ok(reply)
    }
    pub(super) async fn desktop_request(
        &mut self,
        ctx: &Ctx,
        method: &str,
        p: Value,
    ) -> Result<Value> {
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        if !lan(peer.address.ip()) || method == "offer_key" && !self.sessions.contains(&peer.device)
        {
            return Err(denied());
        }
        let mut args = json!({"desktop":true});
        if method == "offer_key" {
            args["acoustid"] = p["acoustid"].clone()
        }
        let signed = auth::sign(
            self.key.as_ref().ok_or_else(denied)?,
            &peer.device,
            method,
            args,
            now(),
        );
        let mut reply = transport::send(peer.address, &peer.certificate, signed).await?;
        if method == "key_status" {
            if !reply.is_object() {
                return Err(failed());
            }
            reply["peer_pin"] = json!(transport::fingerprint(&peer.certificate)?);
            let has = reply["has_acoustid_key"].as_bool();
            if has != self.has_acoustid_key {
                self.has_acoustid_key = has;
                ctx.announce(
                    "server.keys_changed",
                    json!({"has_acoustid_key":has,"updated":reply["updated"].as_u64()}),
                );
            }
        }
        Ok(reply)
    }
}
