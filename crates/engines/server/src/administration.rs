use super::*;

impl Server {
    pub(super) async fn current_admin_set(&mut self, ctx: &Ctx) -> Value {
        if self.host {
            return Value::Bool(ctx.data_dir().join(PASSWORD_FILE).exists());
        }
        let (Some(peer), Some(key)) = (&self.peer, &self.key) else {
            return ctx.settings().get()["admin_set"].clone();
        };
        if let Some((at, value)) = &self.admin_status
            && at.elapsed().as_secs() < 30
        {
            return value.clone();
        }
        // Never route an admin probe over an away-from-home fallback.
        let mut value = self
            .admin_status
            .as_ref()
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| ctx.settings().get()["admin_set"].clone());
        if lan(peer.address.ip()) {
            let packet = auth::sign(key, &peer.device, "admin_status", json!({}), now());
            if let Ok(Ok(reply)) = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                transport::send(peer.address, &peer.certificate, packet),
            )
            .await
                && reply["admin_set"].is_boolean()
            {
                value = reply["admin_set"].clone();
                if reply["admin"] == true {
                    self.sessions.insert(peer.device.clone());
                } else {
                    self.sessions.remove(&peer.device);
                }
            }
        }
        self.admin_status = Some((std::time::Instant::now(), value.clone()));
        value
    }

    pub(super) fn has_household(ctx: &Ctx) -> Result<bool> {
        ctx.data_dir()
            .parent()
            .ok_or_else(failed)?
            .join("remote/household.json")
            .try_exists()
            .map_err(|_| failed())
    }
    pub(super) async fn refresh_authority(&mut self, ctx: &Ctx, device: &str) -> Result<bool> {
        if Self::has_household(ctx)? {
            self.sessions.remove(device);
            let status = ok(ctx
                .ask(
                    "remote",
                    "profile_dispatch",
                    json!({"method":"admin_authority","device":device,"params":{}}),
                )
                .await)?;
            if status["linked"] == true && status["admin"] == true {
                self.sessions.insert(device.into());
            }
        }
        Ok(self.sessions.contains(device))
    }
    pub(super) async fn admin_action(
        &mut self,
        ctx: &Ctx,
        device: &str,
        ip: IpAddr,
        m: &str,
        p: Value,
    ) -> Result<Value> {
        match m {
            "admin_claim" => {
                // Once household profiles exist, only the local server may bootstrap admin.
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
                if ctx
                    .data_dir()
                    .join("admin.phc")
                    .try_exists()
                    .map_err(|_| failed())?
                {
                    return Err(denied());
                }
                access::Guard::set(&ctx.data_dir(), &parse::<Admin>(p)?.password)?;
                self.registry()?.set_role(device, "admin")?;
                self.sessions.insert(device.into());
                return Ok(Value::Null);
            }
            "admin_unlock" => {
                self.admin
                    .check(&ctx.data_dir(), ip, &parse::<Admin>(p)?.password, now())?;
                let name = self.registry()?.device_name(device)?;
                ok(ctx.ask("remote","profile_dispatch",json!({"method":"unlock_pair","device":device,"name":name,"admin":true,"params":{}})).await)?;
                self.sessions.insert(device.into());
                self.share_unlocks
                    .insert(device.into(), std::time::Instant::now());
                return Ok(Value::Null);
            }
            "admin" => {
                if !self.refresh_authority(ctx, device).await?
                    && (Self::has_household(ctx)?
                        || self.registry()?.controller(device)?.as_deref() != Some("admin"))
                {
                    return Err(denied());
                }
            }
            _ => return Err(denied()),
        }
        let engine = p["engine"].as_str().ok_or_else(bad)?;
        let method = p["method"].as_str().ok_or_else(bad)?;
        let params = p["params"].clone();
        match (engine, method) {
            ("server", "lab_editor") => Self::lab_editor(ctx, params),
            ("server", "hitlist") => self.hitlist(ctx, None),
            ("server", "edit_hitlist") => hitlist::change(ctx, params),
            ("server", "devices" | "revoke" | "backups" | "backup_now") => {
                self.manage(method, params)
            }
            ("core", "settings.get" | "settings.set")
                if !matches!(
                    params["engine"].as_str(),
                    Some("server" | "genius" | "addons")
                ) =>
            {
                ok(ctx.ask(engine, method, params).await)
            }
            (
                "library",
                "folders" | "add_folder" | "remove_folder" | "rescan" | "home" | "set_home",
            )
            | (
                "addons",
                "app_status" | "app_check" | "app_install" | "list" | "enable" | "disable",
            ) => ok(ctx.ask(engine, method, params).await),
            ("downloader", "upload_source" | "inspect_source" | "add_source") => {
                let mut params = params;
                params
                    .as_object_mut()
                    .ok_or_else(bad)?
                    .insert("_device".into(), json!(device));
                ok(ctx.ask(engine, method, params).await)
            }
            ("library", "scan") => ok(ctx.ask(engine, "rescan", params).await),
            // #327: an unlocked admin gets the server's own screens, except host-only actions.
            _ if !web_server::host_only(engine, method, &params) => {
                let request = Request {
                    id: 0,
                    engine: engine.parse().map_err(|_| bad())?,
                    method: method.into(),
                    params,
                    origin: Origin::LocalUi,
                };
                ok(ctx.local_admin(request).await)
            }
            _ => Err(ApiError::new(
                ErrorCode::Denied,
                "Only on the server itself. Open AMP Verse on that computer for this.",
            )),
        }
    }
    pub(super) fn manage(&mut self, m: &str, p: Value) -> Result<Value> {
        match m {
            "set_role" => {
                let id = p["device"].as_str().ok_or_else(bad)?;
                self.registry()?
                    .set_role(id, p["role"].as_str().ok_or_else(bad)?)?;
                self.sessions.remove(id);
                self.share_unlocks.remove(id);
                if let Some(web) = &self.web {
                    web.revoke(id);
                }
                Ok(Value::Null)
            }
            "devices" => {
                let mut d = self.registry()?.devices();
                if self.web.is_some() {
                    d.as_array_mut()
                        .ok_or_else(failed)?
                        .extend(web_server::browser_devices(
                            &self.profile.join("engines/server"),
                        )?);
                } else if d.is_null() {
                    return Err(failed());
                }
                Ok(d)
            }
            "revoke" => {
                let device = parse::<DeviceId>(p)?.device;
                if device.starts_with("browser:") {
                    web_server::revoke_browser(&self.profile.join("engines/server"), &device)?;
                } else {
                    self.registry()?.revoke(&device)?;
                }
                self.collections.uploads.cancel(&device);
                self.sessions.remove(&device);
                self.share_unlocks.remove(&device);
                self.commands.revoke(&device);
                if let Some(web) = &self.web {
                    web.revoke(&device);
                }
                Ok(Value::Null)
            }
            "backups" => backup::list(&self.profile),
            "backup_now" => backup::create(&self.profile),
            "restore" => backup::restore(&self.profile, &parse::<Restore>(p)?.backup),
            _ => Err(denied()),
        }
    }
    pub(super) async fn web_request(&mut self, ctx: &Ctx, p: Value) -> Result<Value> {
        let device = p["device"].as_str().ok_or_else(denied)?.to_owned();
        let ip: IpAddr = parse(p["ip"].clone())?;
        if !self.web_unlocked(ctx, &device).await? || !discovery::same_lan(ip) {
            return Err(denied());
        }
        if p["engine"] == "server" && p["method"] == "web_authority" {
            return Ok(json!(true));
        }
        if p["engine"] == "remote" && p["method"].as_str().is_some_and(web_server::admin_profile) {
            let name = self.registry()?.device_name(&device)?;
            return ok(ctx.ask("remote","profile_dispatch",json!({"method":p["method"],"params":p["params"],"device":device,"ip":ip,"name":name,"local":ip.is_loopback(),"server":!self.desktop && ip.is_loopback(),"admin":true})).await);
        }
        self.admin_action(ctx, &device, ip, "admin", p).await
    }
}
