use super::*;

// Paired music streams use Opus on every network. File copies keep their original bytes.
pub(super) fn music_route(mut p: Value) -> Value {
    if p["playback"] == true && p["sha256"] != true {
        p["require_opus"] = json!(true);
        p["jellyfin"] = json!(false);
    }
    p
}

impl Server {
    pub(super) async fn incoming(
        &mut self,
        ctx: &Ctx,
        peer: SocketAddr,
        packet: &Value,
    ) -> Result<Value> {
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
            // until ICQ has durably attached a restricted device profile.
            if let Outcome::Error(e) = ctx
                .ask(
                    "icq",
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
        let on_lan = !internet && (peer.ip().is_loopback() || discovery::same_lan(peer.ip()));
        let local = on_lan || (!internet && discovery::trusted_vpn(&config, peer.ip()));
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
            let mut result = registry.renew(&device, token, now())?;
            if result["renewed"] == true && Self::has_household(ctx)? {
                let binding = ok(ctx
                    .ask(
                        "icq",
                        "profile_dispatch",
                        json!({"method":"handshake","device":device,"params":{}}),
                    )
                    .await)?;
                result["profile"] = binding["profile"].clone();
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
            return self
                .collections
                .uploads
                .receive(ctx, &device, &name, p)
                .await;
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
            if method == "share_delete_station" && !self.registry()?.controller_media(&device)? {
                return Err(denied());
            }
            if !(matches!(method, "profiles" | "device_rename")
                || method.starts_with("profile_")
                || matches!(
                    method,
                    "borders"
                        | "requests"
                        | "share_items"
                        | "share_request"
                        | "share_delete_station"
                        | "share_grant"
                        | "share_decline"
                        | "share_grants"
                        | "share_revoke"
                ))
                || method == "profile_dispatch"
            {
                return Err(denied());
            }
            let reply=ok(ctx.ask("icq","profile_dispatch",json!({"method":method,"params":p["params"],"device":device,"name":name,"ip":peer.ip(),"admin":!internet && self.sessions.contains(&device)})).await)?;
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
                let ack = self
                    .collections
                    .playlist_transfers
                    .accept(ctx, &device, &p)?;
                // Reconcile sharing ownership even when bytes are unchanged, e.g.
                // after a profile link or an interrupted previous registration.
                if ack["changed"].is_boolean() || ack["unchanged"] == true {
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
            if p["op"] == "shares" {
                use server_shares::Access;
                let unlocked = self
                    .share_unlocks
                    .get(&device)
                    .is_some_and(|t| t.elapsed().as_secs() < 900);
                let access = if !local {
                    Access::Paired
                } else if !on_lan {
                    Access::TrustedVpn(unlocked)
                } else if unlocked {
                    Access::Unlocked
                } else {
                    Access::Locked
                };
                if p["input"]["action"] == "unlock" {
                    if !local {
                        return Err(denied());
                    }
                    let list = json!({"op":"shares","input":{"action":"list"}});
                    let rights = icq::dispatch(ctx, &device, &list, access).await?;
                    if rights["canUnlock"] != true && rights["admin"] != true {
                        return Err(denied());
                    }
                    let password = p["input"]["password"].as_str().ok_or_else(bad)?;
                    self.admin
                        .check(&ctx.data_dir(), peer.ip(), password, now())?;
                    self.share_unlocks.insert(device, std::time::Instant::now());
                    return Ok(Value::Null);
                }
                return icq::dispatch(ctx, &device, &p, access).await;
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
                        return stream_for(
                            ctx,
                            music_route(p),
                            profile_limits(ctx, &device).await?,
                        )
                        .await;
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
                        Some(
                            "queue"
                                | "setup_status"
                                | "learning.status"
                                | "setup"
                                | "upload"
                                | "assist"
                        )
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
            "stream" => stream_for(ctx, music_route(p), profile_limits(ctx, &device).await?).await,
            "genius_request" => {
                let method = p["method"].as_str().ok_or_else(bad)?;
                if method == "assist" {
                    if !local
                        || !self.host
                        || (role.is_some() && !self.registry()?.controller_media(&device)?)
                    {
                        return Err(denied());
                    }
                    let claim = p["params"].get("ids");
                    let ids = match claim {
                        Some(Value::Array(ids)) if ids.len() <= 5 => json!(ids),
                        Some(_) => return Err(bad()),
                        None => ok(ctx.ask("genius", "assist", json!({})).await)?,
                    };
                    let limits = profile_limits(ctx, &device).await?;
                    let visible = ok(ctx
                        .ask(
                            "library",
                            "has_songs",
                            json!({"ids":ids,"assist":true,"_limits":limits}),
                        )
                        .await)?;
                    let allowed: Vec<_> = ids
                        .as_array()
                        .ok_or_else(bad)?
                        .iter()
                        .zip(visible.as_array().ok_or_else(denied)?)
                        .filter_map(|(id, yes)| (yes == true).then_some(id))
                        .collect();
                    if claim.is_some() {
                        return ok(ctx.ask("genius", "assist", json!({"ids":allowed})).await);
                    }
                    return Ok(json!(allowed));
                }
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
                    let receipt = self.upload(ctx, &device, &p["params"])?;
                    if local && p["params"]["stage"] == "deep" {
                        let ctx = ctx.clone();
                        let id = p["params"]["id"].clone();
                        tokio::spawn(async move {
                            ctx.ask("genius", "assist", json!({"returned":id})).await;
                        });
                    }
                    return Ok(receipt);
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
    pub(super) async fn receive_packet(&mut self, ctx: &Ctx, p: Value) -> Result<Value> {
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
        reply
    }
}
