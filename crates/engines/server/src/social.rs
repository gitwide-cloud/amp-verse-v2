use super::*;

impl Server {
    pub(super) async fn local_icq_request(
        &mut self,
        ctx: &Ctx,
        p: Value,
        origin: Origin,
    ) -> Result<Value> {
        let m = "icq";
        if !matches!(origin, Origin::LocalUi) {
            return Err(denied());
        }
        if self.host {
            return self.icq_request(ctx, "host", &p, true).await;
        }
        // Keep share administration on the paired address, even after a mobile handoff.
        if p["op"] == "shares"
            && !matches!(
                p["input"]["action"].as_str(),
                Some("list" | "open" | "read")
            )
        {
            let peer = self.peer.as_ref().ok_or_else(denied)?;
            if !lan(peer.address.ip()) {
                return Err(denied());
            }
            let key = self.key.as_ref().ok_or_else(denied)?;
            let packet = auth::sign(key, &peer.device, m, p, now());
            return transport::send(peer.address, &peer.certificate, packet).await;
        }
        if p["op"] == "m3u" {
            use sha2::{Digest, Sha256};
            let peer = self.peer.as_ref().ok_or_else(denied)?;
            let source = format!("{:x}", Sha256::digest(peer.certificate.as_bytes()));
            let mut result = self.send(ctx, m, p).await?;
            result["source"] = json!(source);
            return Ok(result);
        }
        self.send(ctx, m, p).await
    }
}
