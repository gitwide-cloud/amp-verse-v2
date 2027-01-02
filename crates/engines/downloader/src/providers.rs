use super::*;
impl Downloader {
    pub(super) async fn manage_provider(
        &mut self,
        m: &str,
        p: Value,
        ctx: &Ctx,
    ) -> Result<Value, ApiError> {
        if m == "upload_source" {
            let dir = ctx.data_dir().join("staging");
            let chunk = parse(p)?;
            return tokio::task::spawn_blocking(move || upload::append(&dir, chunk))
                .await
                .map_err(|_| failed())?;
        }
        let managed = ctx.data_dir().join("providers");
        if m == "remove_source" {
            let name = parse::<RemoveSource>(p)?.name;
            if self.queue.using_provider(&name) {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Wait for this source's active downloads to finish.",
                ));
            }
            let key = name.clone();
            tokio::task::spawn_blocking(move || source::remove(&managed, &key))
                .await
                .map_err(|_| failed())?
                .map_err(source::error)?;
            self.pending = None;
            ctx.announce(
                "downloader.providers",
                json!({"name":name,"action":"removed"}),
            );
            return Ok(Value::Null);
        }
        if matches!(m, "inspect_source" | "add_source") {
            if let Some(device) = p.get("_device") {
                upload::authorize(
                    &ctx.data_dir().join("staging"),
                    device.as_str().ok_or_else(bad)?,
                    p["path"].as_str().ok_or_else(bad)?,
                )?;
            }
            let request = parse::<SourcePath>(p)?;
            let path = request.path.clone();
            if m == "inspect_source" {
                self.pending = None;
                let trusted = self.providers.clone();
                let mut snapshot = tokio::task::spawn_blocking(move || {
                    let mut snapshot = source::inspect(path)?;
                    snapshot.inspect_conflict(&managed, trusted.as_deref())?;
                    Ok::<_, &'static str>(snapshot)
                })
                .await
                .map_err(|_| failed())?
                .map_err(source::error)?;
                self.mobile
                    .review(&mut snapshot)
                    .await
                    .map_err(source::error)?;
                let review = json!(snapshot.review);
                if !cfg!(target_os = "android") || snapshot.review.runtime == "direct" {
                    self.pending = Some(snapshot);
                }
                return Ok(review);
            }
            if cfg!(target_os = "android")
                && !self
                    .pending
                    .as_ref()
                    .is_some_and(|s| s.review.runtime == "direct")
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Android requires a direct audio source without a program.",
                ));
            }
            let snapshot = self
                .pending
                .take()
                .filter(|s| s.path == path)
                .ok_or_else(|| source::error("Check this source before adding it."))?;
            if request.conflict.as_deref() == Some("replace")
                && self.queue.using_provider(&snapshot.review.name)
            {
                return Err(ApiError::new(
                    ErrorCode::Busy,
                    "Wait for this source's active downloads to finish.",
                ));
            }
            let review = snapshot
                .install(managed, self.providers.clone(), request)
                .await
                .map_err(source::error)?;
            ctx.announce(
                "downloader.providers",
                json!({"name":review["name"],"action":"added"}),
            );
            return Ok(review);
        }
        if m == "sync_sources" {
            return source::apply(ctx, p);
        }
        Err(bad())
    }
    pub(super) async fn provider_request(
        &mut self,
        m: &str,
        p: Value,
        ctx: &Ctx,
    ) -> Result<Value, ApiError> {
        let managed = ctx.data_dir().join("providers");
        let mut registry = provider::Registry::sources(&managed, self.providers.as_deref())
            .map_err(|_| failed())?;
        if m == "export_sources" {
            return self.mobile.export(&registry).await;
        }
        registry.include_mirror(ctx).map_err(|_| failed())?;
        if registry.all().is_empty() {
            if m == "providers" {
                return Ok(json!([]));
            }
            if m == "detect" {
                return Ok(json!({"provider":null}));
            }
            return Err(ApiError::new(
                ErrorCode::NotInstalled,
                "Install a download provider first.",
            ));
        };

        // Which source handles a pasted link (issue 360: the screen picks the source for you).
        if m == "detect" {
            let found = p["url"]
                .as_str()
                .and_then(|u| url::Url::parse(u.trim()).ok())
                .and_then(|u| {
                    registry
                        .all()
                        .iter()
                        .find(|v| v.accepts(&u))
                        .map(|v| v.name().to_string())
                });
            return Ok(json!({"provider":found}));
        }
        if m == "providers" {
            if p["details"] == true {
                let mut rows = Vec::new();
                for v in registry.all() {
                    let removable = source::managed_root(&managed, v.name())
                        .and_then(|root| root.canonicalize().map_err(|_| "Invalid source folder."))
                        .is_ok_and(|root| root == v.dir);
                    let mut row =
                        json!({"name":v.name(),"audio_streams":v.streams(),"removable":removable});
                    if v.dir.as_os_str().is_empty() {
                        row["synced"] = json!(true);
                    } else if v.manifest.amp_runtime.as_deref() == Some("python") {
                        row["mobile"] = json!(self.mobile.description(v).await);
                    }
                    rows.push(row);
                }
                return Ok(Value::Array(rows));
            }
            return Ok(json!(
                registry.all().iter().map(|p| p.name()).collect::<Vec<_>>()
            ));
        }
        self.execute(m, p, ctx, registry).await
    }
}
