use super::*;

impl Server {
    pub(super) fn lab_editor(ctx: &Ctx, p: Value) -> Result<Value> {
        let mut cfg = ctx.settings().get();
        if let Some(value) = p.get("enabled") {
            let enabled = value.as_bool().ok_or_else(bad)?;
            cfg["lab_editor"] = json!(enabled);
            ctx.settings().set(cfg)?;
            return Ok(json!(enabled));
        }
        Ok(json!(cfg["lab_editor"] == true))
    }

    pub(super) async fn local_control(&mut self, ctx: &Ctx, m: &str, p: Value) -> Result<Value> {
        #[cfg(target_os = "android")]
        if !self.host && matches!(m, "discover" | "resolve_pair_link" | "pair_lan" | "connect") {
            let plugin = MOBILE_VAULT.get().ok_or_else(failed)?;
            request_lan_permission(move || plugin(json!({"lanPermission":true}))).await?;
        }
        match m {
            "lab_editor" if self.host => Self::lab_editor(ctx, p),
            "hitlist" => self.hitlist(ctx, None),
            "edit_hitlist" if self.host => hitlist::change(ctx, p),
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
                for field in [
                    "peer",
                    "remote",
                    "controller",
                    "admin_set",
                    "server_name",
                    "handshake_profile",
                ] {
                    s[field] = Value::Null;
                }
                ctx.settings().set(s)?;
                let peer = self.peer.take();
                let key = self.key.take();
                self.delivery.media = Default::default();
                self.admin_status = None;
                self.has_acoustid_key = None;
                self.poller = None;
                self.reconnect = None;
                self.handshake_ok = false;
                self.sessions.clear();
                self.attach_catalog(ctx, false);
                ctx.announce("server.identity_changed", json!({}));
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
                let challenge = match self.send(ctx, "renew_start", json!({})).await {
                    Ok(v) => v,
                    Err(e) => {
                        self.handshake_ok = false;
                        return Err(e);
                    }
                };
                let token = challenge["challenge"]
                    .as_str()
                    .filter(|t| t.len() == 32)
                    .ok_or_else(bad)?;
                let result = match self
                    .send(ctx, "renew_finish", json!({"challenge":token}))
                    .await
                {
                    Ok(v) => v,
                    Err(e) => {
                        self.handshake_ok = false;
                        return Err(e);
                    }
                };
                if result["renewed"] != true {
                    return Err(denied());
                }
                self.admin_status = None;
                let mut cfg = ctx.settings().get();
                let was_revoked = cfg["metadata_revoked"] == true;
                let changed =
                    result["profile"].is_string() && result["profile"] != cfg["handshake_profile"];
                if result["profile"].is_string() {
                    cfg["handshake_profile"] = result["profile"].clone();
                }
                cfg["metadata_revoked"] = json!(false);
                if changed {
                    cfg["catalog_epoch"] = json!(format!("{:032x}", rand::random::<u128>()));
                    cfg["dj_source"] = Value::Null;
                }
                if cfg != ctx.settings().get() {
                    ctx.settings().set(cfg)?;
                }
                if changed || was_revoked {
                    self.attach_catalog(ctx, false);
                    ctx.announce("server.identity_changed", json!({}));
                } else if !self.handshake_ok {
                    self.refresh_metadata(ctx, false);
                }
                self.handshake_ok = true;
                Ok(result)
            }
            "connect" | "pair_lan" => {
                let result = self.connect(ctx, p, m == "pair_lan").await?;
                self.sessions.clear();
                self.poll(ctx)?;
                self.attach_catalog(ctx, false);
                ctx.announce("server.identity_changed", json!({}));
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
                self.share_unlocks.clear();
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
