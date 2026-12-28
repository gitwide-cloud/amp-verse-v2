use super::*;

impl Server {
    pub(super) async fn profile_request(
        &mut self,
        ctx: &Ctx,
        p: Value,
        caller: &str,
    ) -> Result<Value> {
        let m = "profile_call";
        if caller != "remote" {
            return Err(denied());
        }
        if self.host {
            return Ok(json!({"local":true,"server":!self.desktop,"name":discovery::name(ctx)}));
        }
        let peer = self.peer.as_ref().ok_or_else(denied)?;
        if !lan(peer.address.ip()) {
            return Err(denied());
        }
        let cached = self.mirrored(ctx, m, &p);
        if matches!(p["method"].as_str(), Some("profiles" | "share_items"))
            && self.catalog_sync.mirror.scope.is_some()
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
        Ok(json!({"reply":reply}))
    }
}
pub(super) async fn profile_identity(ctx: &Ctx, device: &str, p: &Value) -> Result<Value> {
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
pub(super) async fn check_genius_catalog(
    ctx: &Ctx,
    device: &str,
    method: &str,
    params: &Value,
) -> Result<()> {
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

pub(super) async fn profile_limits(ctx: &Ctx, device: &str) -> Result<Value> {
    Ok(profile_identity(ctx, device, &Value::Null).await?["limits"].clone())
}
