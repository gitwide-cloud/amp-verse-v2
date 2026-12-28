use super::*;

const REQUIRED: [&str; 3] = ["net.lan", "files", "library.read"];
impl Server {
    pub fn lite_desktop(enabled: impl Fn() -> bool + Send + std::marker::Sync + 'static) -> Self {
        Self {
            remote_enabled: Some(Box::new(enabled)),
            ..Self::desktop()
        }
    }

    pub(super) fn restore_peer(&mut self, ctx: &Ctx) -> Result<()> {
        let value = ctx.settings().get()["peer"].clone();
        if value.is_null() {
            return Ok(());
        }
        let peer: Peer = parse(value)?;
        #[cfg(all(not(test), not(target_os = "android")))]
        if let Ok(bytes) = vault(&peer)?.get_secret() {
            self.key = Some(SigningKey::from_bytes(
                &bytes.try_into().map_err(|_| failed())?,
            ));
        }
        #[cfg(target_os = "android")]
        {
            let Ok(key) = mobile_key(&peer, None) else {
                return Ok(());
            };
            self.key = Some(key);
        }
        self.peer = Some(peer);
        Ok(())
    }

    pub(super) fn refresh_remote(&mut self, ctx: &Ctx) -> Result<()> {
        let Some(enabled) = &self.remote_enabled else {
            return Ok(());
        };
        let local = !enabled();
        if local == self.local_only {
            return Ok(());
        }
        if local {
            self.poller = None;
            self.peer = None;
            self.key = None;
            self.admin_status = None;
        } else {
            self.restore_peer(ctx)?;
        }
        self.local_only = local;
        if !self.host {
            self.attach_catalog(ctx, !local);
            self.poll(ctx)?;
        }
        Ok(())
    }

    pub fn desktop() -> Self {
        Self {
            desktop: true,
            ..Self::default()
        }
    }

    pub(super) async fn begin_sharing(&mut self, ctx: &Ctx) -> Result<()> {
        let cfg = ctx.settings().get();
        if !REQUIRED
            .iter()
            .all(|k| cfg["desktop_host"]["grants"][*k] == true)
        {
            return Err(ApiError::new(
                ErrorCode::Denied,
                "Allow network, file and library access to share this desktop.",
            ));
        }
        self.auth = Some(auth::Auth::open(&ctx.data_dir())?);
        self.host = true;
        if cfg["lan"] == true {
            self.listen(ctx).await?;
        }
        Ok(())
    }

    pub(super) fn end_sharing(&mut self) {
        self.collections.uploads = Default::default();
        self.web = None;
        self.advertisement = None;
        self.listener = None;
        self.auth = None;
        self.host = false;
    }

    pub(super) async fn desktop_host(&mut self, ctx: &Ctx, p: Value) -> Result<Value> {
        let before = ctx.settings().get();
        let mut cfg = before.clone();
        let method = p["method"].as_str().ok_or_else(bad)?;
        let mut state = cfg["desktop_host"].clone();
        match method {
            "status" => {
                return Ok(
                    json!({"installed":state.is_object(),"enabled":state["enabled"]==true,"running":self.host,"grants":state["grants"]}),
                );
            }
            "install" if state.is_null() => state = json!({"enabled":false,"grants":{}}),
            _ if !state.is_object() => {
                return Err(ApiError::new(
                    ErrorCode::NotInstalled,
                    "Install Server first.",
                ));
            }
            "open" if self.host && state["enabled"] == true => return launcher::open_desktop(),
            "open" => {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Enable Server in Add-ons before opening its launcher.",
                ));
            }
            "remove" => state = Value::Null,
            "grant" => {
                let permission = p["permission"].as_str().ok_or_else(bad)?;
                if !REQUIRED.contains(&permission) {
                    return Err(bad());
                }
                let on = p["on"].as_bool().ok_or_else(bad)?;
                state["grants"][permission] = json!(on);
                if !on {
                    state["enabled"] = json!(false);
                }
            }
            "enable" => state["enabled"] = json!(true),
            "disable" => state["enabled"] = json!(false),
            _ => return Err(bad()),
        }
        let enabled = state["enabled"] == true;
        if enabled != self.host || !enabled {
            cfg["lan"] = json!(enabled);
        }
        cfg["desktop_host"] = state;
        ctx.settings().set(cfg)?;
        if enabled != self.host {
            if enabled {
                if let Err(e) = self.begin_sharing(ctx).await {
                    self.end_sharing();
                    ctx.settings().set(before)?;
                    return Err(e);
                }
            } else {
                self.end_sharing();
                launcher::close_desktop();
            }
            self.sessions.clear();
            self.admin_status = None;
            self.poll(ctx)?;
            self.attach_catalog(ctx, false);
        }
        Ok(json!({"needs":[]}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn lite_requires_remote_but_keeps_host_install_available() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        let tmp = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), tmp.path().join("engines/server"));
        let active = Arc::new(AtomicBool::new(false));
        let flag = active.clone();
        let mut server = Server::lite_desktop(move || flag.load(Ordering::Relaxed));
        server.start(ctx.clone()).await.unwrap();
        let request = |method: &str, origin| Request {
            id: 1,
            engine: "server".parse().unwrap(),
            method: method.into(),
            params: json!({"method":"status"}),
            origin,
        };
        let status = || {
            request(
                "desktop_host",
                Origin::Engine {
                    engine: "addons".parse().unwrap(),
                },
            )
        };
        assert_eq!(
            server
                .run(&ctx, request("sync", Origin::LocalUi))
                .await
                .unwrap_err()
                .code,
            ErrorCode::NotInstalled
        );
        assert_eq!(
            server.run(&ctx, status()).await.unwrap()["installed"],
            false
        );
        active.store(true, Ordering::Relaxed);
        server.run(&ctx, status()).await.unwrap();
        assert!(!server.local_only);
        active.store(false, Ordering::Relaxed);
        server.run(&ctx, status()).await.unwrap();
        assert!(server.local_only && server.peer.is_none() && server.poller.is_none());
    }

    #[tokio::test]
    async fn server_browse_open_requires_install_and_enable_without_side_effects() {
        let tmp = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("server".parse().unwrap(), tmp.path().into());
        let mut server = Server::desktop();
        let open = json!({"method":"open"});
        assert_eq!(
            server
                .desktop_host(&ctx, open.clone())
                .await
                .unwrap_err()
                .code,
            ErrorCode::NotInstalled
        );
        server
            .desktop_host(&ctx, json!({"method":"install"}))
            .await
            .unwrap();
        assert_eq!(
            server.desktop_host(&ctx, open).await.unwrap_err().code,
            ErrorCode::Denied
        );
        assert!(!server.host && server.listener.is_none());
        assert_eq!(ctx.settings().get()["desktop_host"]["enabled"], false);
    }

    #[tokio::test]
    async fn server_browse_launcher_counts_shared_songs_without_a_tray_host() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("server".parse().unwrap(), tmp.path().into());
        fake.replies
            .lock()
            .unwrap()
            .insert("library.stats".into(), Outcome::Ok(json!({"songs":42})));
        let mut s = Server::desktop();
        s.auth = Some(auth::Auth::open(tmp.path()).unwrap());
        let status = s.launcher_status(&ctx).await.unwrap();
        assert_eq!(status["songs"], 42);
        assert_eq!(status["addresses"], json!([]));
        assert!(s.listener.is_none());
    }
    #[tokio::test]
    async fn desktop_host_is_opt_in_and_revocable() {
        let d = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("server".parse().unwrap(), d.path().join("engines/server"));
        let mut s = Server::desktop();
        s.start(ctx.clone()).await.unwrap();
        s.desktop_host(&ctx, json!({"method":"install"}))
            .await
            .unwrap();
        assert!(!s.host);
        assert!(
            s.desktop_host(&ctx, json!({"method":"enable"}))
                .await
                .is_err()
        );
        for permission in ["net.lan", "files", "library.read"] {
            s.desktop_host(
                &ctx,
                json!({"method":"grant","permission":permission,"on":true}),
            )
            .await
            .unwrap();
        }
        s.desktop_host(&ctx, json!({"method":"enable"}))
            .await
            .unwrap();
        assert!(s.host && s.listener.is_some());
        s.stop().await;
        drop(s);
        let mut s = Server::desktop();
        s.start(ctx.clone()).await.unwrap();
        assert!(s.host && s.listener.is_some());
        s.desktop_host(
            &ctx,
            json!({"method":"grant","permission":"library.read","on":false}),
        )
        .await
        .unwrap();
        assert!(!s.host && s.listener.is_none());
        s.desktop_host(&ctx, json!({"method":"remove"}))
            .await
            .unwrap();
        assert!(ctx.settings().get()["desktop_host"].is_null());
    }
}
