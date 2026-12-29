use crate::wire::*;
use crate::{
    archive, bridge,
    package::{Package, parse_manifest},
    permissions,
    registry::{self, Installed},
};
use amp_core::Core;
use amp_engine_sdk::*;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
use tokio::sync::watch;

pub struct Manager {
    core: Core,
    profile: PathBuf,
    edition: Edition,
    desktop_server: Option<&'static str>,
    checks: crate::catalog::Checks,
    live: BTreeMap<EngineId, watch::Sender<BTreeSet<String>>>,
    failed: BTreeSet<EngineId>,
    background: tokio::task::JoinSet<()>,
    upload: Option<tempfile::NamedTempFile>,
    reviewed: Option<crate::catalog::Reviewed>,
}

fn bad() -> ApiError {
    ApiError::new(ErrorCode::BadParams, "Check the add-on parameters.")
}
fn failed(message: &'static str) -> ApiError {
    ApiError::new(ErrorCode::Failed, message)
}
fn approved(item: &Installed, id: &EngineId) -> Result<Package, ApiError> {
    let mut package = parse_manifest(
        &serde_json::to_vec(&item.approved).map_err(|_| bad())?,
        (!id.is_community()).then_some(id.as_str()),
    )
    .map_err(failed)?;
    if package.id != *id
        || package.version != item.version
        || item.source
            != if id.is_community() {
                "community"
            } else {
                "official"
            }
        || (!id.is_community() && !crate::catalog::official_id(id.as_str()))
    {
        return Err(failed("Invalid add-on registry"));
    }
    package.warnings.clone_from(&item.warnings);
    Ok(package)
}
impl Manager {
    pub fn new(core: Core, profile: PathBuf, edition: Edition) -> Self {
        Self {
            core,
            profile,
            edition,
            desktop_server: None,
            checks: Default::default(),
            live: Default::default(),
            failed: Default::default(),
            background: Default::default(),
            upload: None,
            reviewed: None,
        }
    }
    pub fn desktop_server(mut self, version: Option<&'static str>) -> Self {
        self.desktop_server = version;
        self
    }
    fn needs(core: &Core, p: &Package) -> Vec<EngineId> {
        p.uses
            .iter()
            .filter(|(id, _)| !(p.id.as_str() == "lab" && id.as_str() == "bookshelf"))
            .filter(|(id, _)| !(p.id.as_str() == "bookshelf" && id.as_str() == "podcasts"))
            .filter(|(id, range)| {
                !core.engine_status(id).is_some_and(|(v, state)| {
                    state == "running" && range.parse().is_ok_and(|r| amp_core::compatible(&r, &v))
                })
            })
            .map(|(id, _)| id.clone())
            .collect()
    }
    fn info(&self, p: &Package, installed: Option<&Installed>) -> Value {
        let status = self.core.engine_status(&p.id);
        let state = match status {
            Some((_, "running")) => AddonState::Running,
            None if !self.failed.contains(&p.id) => AddonState::Stopped,
            _ => AddonState::Unavailable,
        };
        let permissions = p
            .permissions
            .iter()
            .map(|r| {
                let granted = installed.is_some_and(|i| i.grants.contains(&r.name));
                let new = installed.is_none_or(|i| {
                    !i.approved["permissions"]
                        .as_array()
                        .is_some_and(|old| old.iter().any(|a| a["name"] == r.name))
                });
                PermissionInfo {
                    name: r.name.clone(),
                    why: r.why.clone(),
                    label: permissions::label(&r.name).unwrap_or_else(|| r.name.clone()),
                    granted,
                    new,
                }
            })
            .collect();
        json!(AddonInfo {
            update: None,
            warnings: p.warnings.clone(),
            id: p.id.clone(),
            name: p.name.clone(),
            icon_letter: p.icon_letter.clone(),
            version: p.version.clone(),
            publisher: p.publisher.clone(),
            description: p.description.clone(),
            official: !p.id.is_community(),
            enabled: installed.is_some_and(|i| i.enabled),
            state,
            permissions,
            size_bytes: p.size_bytes,
            runs_on: "local".into(),
            uses: p.uses.clone(),
            needs: Self::needs(&self.core, p),
            skin_tokens: p.skin_tokens.clone(),
            skin_parts: p.skin_parts.clone(),
            provides: p.provides.clone(),
            trust: if p.id.is_community() {
                permissions::TRUST_NOTICE.into()
            } else {
                format!("{} Signed by AMP Verse.", permissions::TRUST_NOTICE)
            }
        })
    }
    async fn refresh_remote(&self, id: &EngineId, ctx: &Ctx) {
        if id.as_str() == "remote"
            && self.desktop_server.is_some()
            && matches!(self.edition, Edition::Lite)
        {
            ctx.ask("server", "desktop_host", json!({"method":"status"}))
                .await;
        }
    }
    async fn enable(&mut self, id: &EngineId, item: &Installed, ctx: &Ctx) -> Result<(), ApiError> {
        let p = approved(item, id)?;
        if !Self::needs(&self.core, &p).is_empty() {
            return Err(ApiError::new(
                ErrorCode::NotInstalled,
                "Install the required engines first.",
            ));
        }
        if let Some((_, state)) = self.core.engine_status(id) {
            if !self.live.contains_key(id) && !id.is_community() {
                return Err(failed("This engine is already provided by the host."));
            }
            if state == "running" {
                return Ok(());
            }
            self.core.remove(id).await?;
        }
        let home = self.profile.join("addons").join(id.as_str());
        let version = p.version.clone();
        match bridge::connect_package(
            &self.core,
            &home.join(&p.version),
            &home.join("data"),
            &item.approved,
            item.grants.clone(),
            p,
        )
        .await
        {
            Ok(sender) => {
                if !item.enabled
                    && let Err(e) =
                        registry::change(&self.profile, id, &version, |r| r.enabled = true)
                {
                    self.core.remove(id).await?;
                    return Err(failed(e));
                }
                self.failed.remove(id);
                self.live.insert(id.clone(), sender);
                self.refresh_remote(id, ctx).await;
                if id.as_str() == "downloader" && !matches!(self.edition, Edition::Server) {
                    let context = ctx.clone();
                    self.background.spawn(async move {
                        context.ask("server", "downloader_ready", json!({})).await;
                    });
                }
                Ok(())
            }
            Err(message) => {
                self.failed.insert(id.clone());
                ctx.announce("addons.unavailable", json!({"id":id,"reason":message}));
                Err(failed(message))
            }
        }
    }
    // Keep one private file alive through inspection and confirmation. Never write a caller's path.
    fn upload_package(&mut self, p: &Value) -> Result<Value, ApiError> {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use std::io::Write;
        let offset = p["offset"].as_u64().ok_or_else(bad)?;
        let size = p["size"].as_u64().ok_or_else(bad)?;
        let data = p["data"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 512 * 1024)
            .ok_or_else(bad)?;
        let bytes = STANDARD.decode(data).map_err(|_| bad())?;
        if size > crate::package::MAX_PACKAGE
            || offset >= size
            || bytes.len() as u64 > size - offset
        {
            return Err(bad());
        }
        let io = |_| failed("Could not stage this add-on. Check free disk space.");
        if offset == 0 && p["upload"].is_null() {
            self.upload = Some(
                tempfile::Builder::new()
                    .suffix(".ampaddon")
                    .tempfile_in(&self.profile)
                    .map_err(io)?,
            );
        }
        let file = self.upload.as_mut().ok_or_else(bad)?;
        let token = file
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(bad)?
            .to_owned();
        if (offset > 0 && p["upload"] != token)
            || file.as_file().metadata().map_err(io)?.len() != offset
        {
            return Err(bad());
        }
        file.write_all(&bytes).map_err(io)?;
        let mut reply = json!({"upload":token});
        if offset + bytes.len() as u64 == size {
            reply["path"] = json!(file.path());
        }
        Ok(reply)
    }
    async fn handle_local(&mut self, req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
        if req.method == "upload_package" {
            return self.upload_package(&req.params);
        }
        if req.method == "catalog" {
            let catalog = self
                .checks
                .check(&self.profile, ctx, self.desktop_server)
                .await;
            return Ok(json!(catalog));
        }
        let desktop = self
            .desktop_server
            .filter(|_| matches!(req.origin, Origin::LocalUi));
        if let Some(version) = desktop
            && (req.method == "open_server" || req.params["id"] == "server")
        {
            return crate::catalog::server::handle(version, &req, ctx).await;
        }
        let records = registry::load(&self.profile).map_err(failed)?;
        if req.method == "library_actions" {
            // Expose only the current process's approved declarations. A stopped
            // package or a built-in with the same name must never inherit them.
            let mut actions = Vec::new();
            for (id, record) in &records {
                if record.enabled
                    && self.live.contains_key(id)
                    && matches!(self.core.engine_status(id), Some((_, "running")))
                    && let Ok(mut package) = approved(record, id)
                    && let Some(items) = package.contributes.remove("library.actions")
                {
                    actions.extend(items);
                }
            }
            return Ok(Value::Array(actions));
        }
        if req.method == "list" {
            let updates = crate::catalog::ready(&self.profile, &records);
            let mut items = records
                .iter()
                .map(|(id, r)| {
                    let mut info = self.info(&approved(r, id)?, Some(r));
                    if let Some(update) = updates.get(id.as_str())
                        && info["state"] != "unavailable"
                    {
                        info["update"] = json!(update);
                        info["state"] = json!(AddonState::UpdateReady);
                    }
                    Ok(info)
                })
                .collect::<Result<Vec<_>, ApiError>>()?;
            if let Some(version) = desktop
                && let Some(card) = crate::catalog::server::installed(version, ctx).await?
            {
                items.push(card);
            }
            return Ok(Value::Array(items));
        }
        let file = match req.method.as_str() {
            "import" => {
                Some(serde_json::from_value::<Import>(req.params.clone()).map_err(|_| bad())?)
            }
            "inspect" => {
                match serde_json::from_value::<Inspect>(req.params.clone()).map_err(|_| bad())? {
                    Inspect::File(file) => Some(file),
                    Inspect::Installed(_) => None,
                }
            }
            _ => None,
        };
        if let Some(file) = file {
            let path = PathBuf::from(&file.path);
            let profile = self.profile.clone();
            let core = self.core.clone();
            let importing = req.method == "import";
            let p = tokio::task::spawn_blocking(move || {
                if !importing {
                    return archive::inspect(&path);
                }
                registry::import(&profile, &path, |p| {
                    if !Self::needs(&core, p).is_empty() {
                        return Err("Install the required engines first.");
                    }
                    Ok(())
                })
            })
            .await
            .map_err(|_| failed("Package check failed"))?
            .map_err(failed)?;
            if importing {
                if self
                    .upload
                    .as_ref()
                    .is_some_and(|f| f.path() == std::path::Path::new(&file.path))
                {
                    self.upload = None;
                }
                self.failed.remove(&p.id);
                ctx.announce("addons.changed", json!({"id":p.id}));
            }
            return Ok(self.info(&p, records.get(&p.id)));
        }
        let id = EngineId::new(req.params["id"].as_str().ok_or_else(bad)?)?;
        if req.method == "install" {
            let _: AddonId = serde_json::from_value(req.params).map_err(|_| bad())?;
            if !crate::catalog::official_id(id.as_str())
                || records.contains_key(&id)
                || self.core.engine_status(&id).is_some()
            {
                return Err(bad());
            }
            let catalog = self
                .checks
                .check(&self.profile, ctx, self.desktop_server)
                .await;
            let (p, dir) = catalog
                .stage(id.as_str(), &self.profile, ctx, self.reviewed.take())
                .await
                .map_err(failed)?;
            let needs = Self::needs(&self.core, &p);
            if !needs.is_empty() {
                return Ok(json!({"needs":needs}));
            }
            let p = registry::commit(&self.profile, p, dir).map_err(failed)?;
            ctx.announce("addons.changed", json!({"id":id}));
            return Ok(self.info(&p, None));
        }
        if !id.is_community() && !self.live.contains_key(&id) {
            if req.method == "inspect"
                && !records.contains_key(&id)
                && self.core.engine_status(&id).is_none()
            {
                let catalog = self
                    .checks
                    .check(&self.profile, ctx, self.desktop_server)
                    .await;
                self.reviewed = None;
                let (package, reviewed) = catalog.inspect(id.as_str()).await.map_err(failed)?;
                self.reviewed = Some(reviewed);
                return Ok(self.info(&package, records.get(&id)));
            }
            let name = match self.edition {
                Edition::Lite => "Lite",
                Edition::Server => "Server",
                Edition::Full => "Full",
            };
            if self.core.engine_status(&id).is_some() || matches!(id.as_str(), "music" | "settings")
            {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    format!("Part of AMP Verse {name}; can't be removed"),
                ));
            }
        }
        let item = records
            .get(&id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotInstalled, "Add-on is not installed."))?;
        let p = approved(item, &id)?;
        match req.method.as_str() {
            "output" => {
                let query: crate::wire::OutputRequest =
                    serde_json::from_value(req.params).map_err(|_| bad())?;
                return Ok(
                    json!({"lines":self.core.addon_output(&query.id,query.lines.unwrap_or(200).min(500) as usize)}),
                );
            }
            "log" => {
                let core = self.core.clone();
                let calls = tokio::task::spawn_blocking(move || core.addon_log(&id))
                    .await
                    .map_err(|_| failed("Cannot read add-on log"))?
                    .map_err(|_| failed("Cannot read add-on log"))?;
                return Ok(json!(calls));
            }
            "update" if item.source == "official" => {
                let request: UpdateRequest =
                    serde_json::from_value(req.params).map_err(|_| bad())?;
                let catalog = self
                    .checks
                    .check(&self.profile, ctx, self.desktop_server)
                    .await;
                let (next, dir) = catalog
                    .stage(id.as_str(), &self.profile, ctx, self.reviewed.take())
                    .await
                    .map_err(failed)?;
                let needs = Self::needs(&self.core, &next);
                if !needs.is_empty() {
                    return Ok(json!({"needs":needs}));
                }
                let added: Vec<_> = next
                    .permissions
                    .iter()
                    .filter(|r| !p.permissions.iter().any(|old| old.name == r.name))
                    .map(|r| r.name.clone())
                    .collect();
                if !added.is_empty() {
                    let approval = UpdateApproval {
                        version: next.version.clone(),
                        permissions: added,
                    };
                    if request.approve.as_ref() != Some(&approval) {
                        return Ok(json!({"approval_required":self.info(&next,Some(item))}));
                    }
                }
                let mut update =
                    registry::Update::prepare(&self.profile, item, &next, dir).map_err(failed)?;
                if self.live.contains_key(&id) {
                    self.core.remove(&id).await?;
                    self.live.remove(&id);
                }
                let result = if item.enabled {
                    self.enable(&id, &update.item, ctx).await
                } else {
                    Ok(())
                };
                if let Err(error) = result.and_then(|_| update.publish().map_err(failed)) {
                    if self.live.contains_key(&id) {
                        self.core.remove(&id).await?;
                        self.live.remove(&id);
                    }
                    drop(update);
                    if item.enabled {
                        self.enable(&id, item, ctx).await?;
                    }
                    return Err(error);
                }
                ctx.announce("addons.changed", json!({"id":id}));
                return Ok(self.info(&next, Some(&update.item)));
            }
            "update" => {
                return Err(ApiError::new(
                    ErrorCode::Denied,
                    "Import a newer community package to update this add-on.",
                ));
            }
            "inspect" => return Ok(self.info(&p, Some(item))),
            "enable" | "retry" => self.enable(&id, item, ctx).await?,
            "disable" | "remove" => {
                let keep_data = if req.method == "remove" {
                    Some(
                        serde_json::from_value::<Remove>(req.params)
                            .map_err(|_| bad())?
                            .keep_data,
                    )
                } else {
                    None
                };
                registry::change(&self.profile, &id, &item.version, |r| r.enabled = false)
                    .map_err(failed)?;
                if self.core.engine_status(&id).is_some() {
                    self.core.remove(&id).await?;
                }
                self.live.remove(&id);
                self.refresh_remote(&id, ctx).await;
                if let Some(keep) = keep_data {
                    registry::uninstall(&self.profile, &id, &item.version, keep).map_err(failed)?;
                }
                self.failed.remove(&id);
            }
            "grant" => {
                let g: Grant = serde_json::from_value(req.params).map_err(|_| bad())?;
                if g.id != id || !p.permissions.iter().any(|r| r.name == g.permission) {
                    return Err(bad());
                }
                let transcript = g.permission == podcast_cues::PERMISSION;
                if transcript {
                    if id.as_str() != "bookshelf"
                        || item.source != "official"
                        || !matches!(req.origin, Origin::LocalUi)
                    {
                        return Err(ApiError::new(
                            ErrorCode::Denied,
                            "Only the local user can change Bookshelf transcript sharing.",
                        ));
                    }
                    if g.on && g.confirm_transcript_sharing != Some(true) {
                        // Old installers grant every listed permission before enabling the package.
                        // Report the unchanged state without interrupting that installation.
                        return Ok(
                            json!({"granted":item.transcript_consent,"confirmation_required":!item.transcript_consent}),
                        );
                    }
                }
                let updated = registry::change(&self.profile, &id, &item.version, |r| {
                    if transcript {
                        r.transcript_consent = g.on;
                    }
                    if g.on {
                        r.grants.insert(g.permission.clone());
                    } else {
                        r.grants.remove(&g.permission);
                    }
                })
                .map_err(failed)?;
                if let Some(sender) = self.live.get(&id) {
                    self.core.grant(&id, &g.permission, g.on)?;
                    sender.send_replace(updated.grants);
                }
            }
            _ => return Err(bad()),
        }
        ctx.announce(
            "addons.changed",
            json!({"id":id,"removed":req.method=="remove"}),
        );
        Ok(Value::Null)
    }
}

#[async_trait::async_trait]
impl Engine for Manager {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "addons".parse().unwrap(),
            module: None,
            version: env!("CARGO_PKG_VERSION").into(),
            methods: [
                "list",
                "library_actions",
                "catalog",
                "install",
                "inspect",
                "import",
                "upload_package",
                "enable",
                "disable",
                "retry",
                "grant",
                "remove",
                "log",
                "output",
                "update",
                "open_server",
            ]
            .into_iter()
            .map(|name| {
                let mut m = MethodSpec::local(name);
                if name == "catalog" {
                    m.timeout_ms = 25000;
                } else if matches!(name, "inspect" | "install" | "update") {
                    m.timeout_ms = 180000;
                } else if matches!(name, "enable" | "retry" | "import") {
                    m.timeout_ms = 120000;
                }
                m
            })
            .chain(app_updates::methods())
            .map(|mut spec| {
                if matches!(
                    spec.name.as_str(),
                    "app_status" | "app_check" | "app_install" | "list" | "enable" | "disable"
                ) {
                    spec.allowed.push(OriginKind::Engine);
                }
                spec
            })
            .collect(),
            topics: vec![
                "addons.changed".into(),
                "addons.output".into(),
                "addons.unavailable".into(),
                "addons.progress".into(),
                "addons.update_ready".into(),
                "addons.catalog_status".into(),
            ],
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, ctx: Ctx) -> Result<(), ApiError> {
        self.background.spawn(crate::catalog::daily(
            self.profile.clone(),
            ctx.clone(),
            self.desktop_server,
            self.checks.clone(),
        ));
        // A damaged registry must not prevent the rest of the host from starting.
        // The list method reports the read error and imports never overwrite it.
        let Ok(records) = registry::load(&self.profile) else {
            return Ok(());
        };
        for (id, item) in records {
            if item.enabled && self.enable(&id, &item, &ctx).await.is_err() {
                self.failed.insert(id);
            }
        }
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        if matches!(&req.origin,Origin::Engine{engine} if engine.as_str()!="server") {
            return Outcome::error(ErrorCode::Denied, "Access was denied.");
        }
        if req.method == "app_check"
            && matches!(req.origin, Origin::LocalUi | Origin::Engine { .. })
        {
            let (reply, _) = tokio::join!(
                app_updates::route(&req, ctx),
                self.checks.check(&self.profile, ctx, self.desktop_server)
            );
            if let Some(reply) = reply {
                return reply;
            }
        } else if let Some(mut reply) = app_updates::route(&req, ctx).await {
            if req.method == "app_status"
                && let Outcome::Ok(Value::Object(ref mut status)) = reply
            {
                status.insert("catalog_status".into(), self.checks.status());
            }
            return reply;
        }
        match self.handle_local(req, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        self.background.shutdown().await;
        self.live.clear();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn podcast_transcript_requires_explicit_local_consent_even_with_legacy_bulk_activation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("addons".parse().unwrap(), root.to_owned());
        let mut manager = Manager::new(
            Core::new(root.to_owned()).unwrap(),
            root.to_owned(),
            Edition::Full,
        );
        let mut package: Package =
            serde_json::from_str(include_str!("../../../../addons/bookshelf/addon.json")).unwrap();
        for path in package
            .entry
            .values()
            .map(String::as_str)
            .chain(["README.md", "icon.png"])
        {
            package
                .files
                .insert(path.to_owned(), format!("sha256:{}", "f".repeat(64)));
        }
        let stage = tempfile::tempdir_in(root).unwrap();
        std::fs::write(
            stage.path().join("addon.json"),
            serde_json::to_vec(&package).unwrap(),
        )
        .unwrap();
        let package = registry::commit(root, package, stage).unwrap();
        let call = |params, origin| Request {
            id: 1,
            engine: "addons".parse().unwrap(),
            method: "grant".into(),
            params,
            origin,
        };
        let permission = podcast_cues::PERMISSION;
        let status = || {
            registry::load(root).unwrap()[&package.id]
                .grants
                .contains(permission)
        };
        for p in &package.permissions {
            let params = json!({"id":package.id,"permission":p.name,"on":true});
            let result = manager
                .handle_local(call(params, Origin::LocalUi), &ctx)
                .await
                .unwrap();
            if p.name == permission {
                assert_eq!(
                    result,
                    json!({"granted":false,"confirmation_required":true})
                );
            } else {
                assert_eq!(result, Value::Null);
                assert!(
                    registry::load(root).unwrap()[&package.id]
                        .grants
                        .contains(&p.name)
                );
            }
        }
        assert!(!status());
        let explicit = json!({"id":package.id,"permission":permission,"on":true,"confirm_transcript_sharing":true});
        assert_eq!(
            manager
                .handle_local(
                    call(
                        explicit.clone(),
                        Origin::Engine {
                            engine: "server".parse().unwrap()
                        }
                    ),
                    &ctx
                )
                .await
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        assert!(!status());
        manager
            .handle_local(call(explicit.clone(), Origin::LocalUi), &ctx)
            .await
            .unwrap();
        assert!(status());
        let off = json!({"id":package.id,"permission":permission,"on":false});
        manager
            .handle_local(call(off, Origin::LocalUi), &ctx)
            .await
            .unwrap();
        assert!(!status());
        // Simulate a registry written by a host that used to grant every permission.
        let path = root.join("addons/registry.json");
        let mut old: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        old["bookshelf"]
            .as_object_mut()
            .unwrap()
            .remove("transcript_consent");
        old["bookshelf"]["grants"]
            .as_array_mut()
            .unwrap()
            .push(json!(permission));
        std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(!status());
        assert!(
            registry::load(root).unwrap()[&package.id]
                .grants
                .contains("player.control")
        );
        manager.core.stop().await;
    }

    #[tokio::test]
    async fn lite_addons_only_require_lite_engines() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path().to_owned()).unwrap();
        for manifest in [
            include_str!("../../../../addons/dj/addon.json"),
            include_str!("../../../../addons/lab/addon.json"),
        ] {
            let package: Package = serde_json::from_str(manifest).unwrap();
            let needs = Manager::needs(&core, &package);
            assert!(needs.iter().any(|id| id.as_str() == "library"));
            assert!(
                needs
                    .iter()
                    .all(|id| matches!(id.as_str(), "library" | "player" | "playlists" | "genius"))
            );
        }
        core.stop().await;
    }

    #[tokio::test]
    async fn podcasts_are_optional_for_bookshelf_only() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path().to_owned()).unwrap();
        let mut package: Package =
            serde_json::from_str(include_str!("../../../../addons/bookshelf/addon.json")).unwrap();
        assert!(
            package
                .permissions
                .iter()
                .any(|g| g.name == podcast_cues::PERMISSION)
        );
        assert!(package.uses.keys().any(|id| id.as_str() == "podcasts"));
        assert!(
            !Manager::needs(&core, &package)
                .iter()
                .any(|id| id.as_str() == "podcasts")
        );
        let podcasts: Package =
            serde_json::from_str(include_str!("../../../../addons/podcasts/addon.json")).unwrap();
        assert!(
            !Manager::needs(&core, &podcasts)
                .iter()
                .any(|id| id.as_str() == "bookshelf")
        );
        package.id = "community.fixture.shelf".parse().unwrap();
        assert!(
            Manager::needs(&core, &package)
                .iter()
                .any(|id| id.as_str() == "podcasts")
        );
        core.stop().await;
    }

    #[tokio::test]
    async fn local_and_admin_status_always_read_the_app_engine() {
        let dir = tempfile::tempdir().unwrap();
        let fake = std::sync::Arc::new(FakeCore::default());
        let ctx = fake.ctx("addons".parse().unwrap(), dir.path().to_owned());
        let mut manager = Manager::new(
            Core::new(dir.path().to_owned()).unwrap(),
            dir.path().to_owned(),
            Edition::Server,
        );
        let mut req = Request {
            id: 1,
            engine: "addons".parse().unwrap(),
            method: "app_status".into(),
            params: json!({}),
            origin: Origin::LocalUi,
        };
        for available in [json!({"tag":"v2.0.0-alpha.2"}), Value::Null] {
            fake.replies.lock().unwrap().insert(
                "updater.status".into(),
                Outcome::Ok(json!({"available":available})),
            );
            let Outcome::Ok(status) = manager.handle(req.clone(), &ctx).await else {
                panic!("missing update status")
            };
            assert_eq!(status, json!({"available":available,"catalog_status":null}));
            req.origin = Origin::Engine {
                engine: "server".parse().unwrap(),
            };
        }
        req.origin = Origin::Engine {
            engine: "player".parse().unwrap(),
        };
        assert!(
            matches!(manager.handle(req,&ctx).await,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
        assert_eq!(fake.calls.lock().unwrap().len(), 2);
    }
}
