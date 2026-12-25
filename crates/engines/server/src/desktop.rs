use super::*;

const REQUIRED: [&str; 3] = ["net.lan", "files", "library.read"];
impl Server {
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
        self.uploads = Default::default();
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
            }
            self.sessions.clear();
            self.admin_status = None;
            self.poll(ctx)?;
            self.attach_catalog(ctx);
        }
        Ok(json!({"needs":[]}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
