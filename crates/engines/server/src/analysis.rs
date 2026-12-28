use super::*;

impl Server {
    pub(super) async fn analysis_request(&mut self, ctx: &Ctx, p: Value, m: &str) -> Result<Value> {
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
        self.send(ctx, m, p).await
    }
}
pub(super) fn relay(ctx: &Ctx) {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        ctx.ask("genius", "relay", json!({"paired":true})).await;
    });
}
