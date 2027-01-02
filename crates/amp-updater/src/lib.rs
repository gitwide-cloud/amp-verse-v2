mod release;
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum Edition {
    Lite,
    Full,
    Server,
}
impl From<bool> for Edition {
    fn from(lite: bool) -> Self {
        if lite { Self::Lite } else { Self::Full }
    }
}
use amp_engine_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use ts_rs::TS;

const FEED: &str = "https://api.github.com/repos/gitwide-cloud/amp-verse-v2/releases?per_page=100";
const BASE: &str = "https://github.com/gitwide-cloud/amp-verse-v2/releases/download";
const MAX_INSTALLER: u64 = 150 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize, TS)]
pub struct Update {
    pub tag: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub notes: String,
}

fn fail(message: &'static str) -> ApiError {
    ApiError::new(ErrorCode::Failed, message)
}
fn bad() -> ApiError {
    ApiError::new(
        ErrorCode::BadParams,
        "Check the update channel or release tag.",
    )
}
fn network(_: reqwest::Error) -> ApiError {
    fail("Cannot reach GitHub releases. Try again later.")
}
fn disk(_: std::io::Error) -> ApiError {
    fail("Cannot store the installer. Check free space and permissions.")
}
fn mismatch() -> ApiError {
    fail("The installer did not match the release. Nothing was installed.")
}
async fn get(url: &str, seconds: u64) -> Result<reqwest::Response, ApiError> {
    let response = reqwest::Client::builder()
        .https_only(true)
        .user_agent("AMP-Verse-v2-Updater")
        .timeout(Duration::from_secs(seconds))
        .build()
        .map_err(network)?
        .get(url)
        .send()
        .await
        .map_err(network)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(fail("GitHub did not return the requested update."));
    }
    Ok(response)
}
#[cfg(target_os = "android")]
static APK_UPDATES: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

#[cfg(any(target_os = "android", test))]
fn android_versions(releases: &[release::Release], alpha: bool) -> Vec<(String, String)> {
    let Some(r) = releases
        .iter()
        .filter(|r| !r.draft && r.tag_name.starts_with("v2.") && (alpha || !r.prerelease))
        .filter_map(|r| Some((release::version(&r.tag_name).ok()?, r)))
        .filter(|(v, r)| r.prerelease == (v.0[3] < 3))
        .max_by_key(|(v, _)| *v)
        .map(|(_, r)| r)
    else {
        return Vec::new();
    };
    let release = std::slice::from_ref(r);
    apk_catalog(release, &[])["addons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let id = a["id"].as_str()?;
            let v = a["version"].as_str()?;
            if v != r.tag_name.strip_prefix('v')? {
                return None;
            }
            addon_asset(release, id).ok()?;
            Some((id.to_owned(), v.to_owned()))
        })
        .collect()
}

#[cfg(any(target_os = "android", test))]
fn mark_updates(rows: &mut [Value], versions: &[(String, String)]) {
    for row in rows {
        let Some((_, new)) = versions.iter().find(|(id, _)| row["id"] == id.as_str()) else {
            continue;
        };
        let Some(old) = row["version"]
            .as_str()
            .and_then(|v| release::version(v).ok())
        else {
            continue;
        };
        if row["official"] == true && release::version(new).is_ok_and(|v| v > old) {
            row["state"] = json!("update_ready");
            row["update"] = json!({"version":new,"notes":"","new_permissions":[]});
        }
    }
}

#[cfg(target_os = "android")]
pub fn mark_android_updates(rows: &mut [Value]) {
    mark_updates(rows, &APK_UPDATES.lock().unwrap());
}
async fn check(installed: &str, edition: Edition, alpha: bool) -> Result<Option<Update>, ApiError> {
    let releases = releases().await?;
    #[cfg(target_os = "android")]
    {
        *APK_UPDATES.lock().unwrap() = android_versions(&releases, alpha);
    }
    release::select(&releases, installed, edition, alpha)
        .map_err(|_| fail("Unknown installed version."))
}
async fn releases() -> Result<Vec<release::Release>, ApiError> {
    let mut response = get(FEED, 20).await?;
    let mut data = Vec::new();
    while let Some(bytes) = response.chunk().await.map_err(network)? {
        if bytes.len() > 4 * 1024 * 1024 - data.len() {
            return Err(fail("Release list too large."));
        }
        data.extend_from_slice(&bytes);
    }
    serde_json::from_slice(&data).map_err(|_| fail("Invalid release list."))
}

pub async fn android_catalog(installed: &[Value]) -> Result<Value, ApiError> {
    Ok(apk_catalog(&releases().await?, installed))
}
fn apk_catalog(releases: &[release::Release], installed: &[Value]) -> Value {
    let latest = releases
        .iter()
        .filter(|r| !r.draft && r.tag_name.starts_with("v2."))
        .filter_map(|r| Some((release::version(&r.tag_name).ok()?, r)))
        .max_by_key(|(version, _)| *version);
    let mut rows = Vec::new();
    if let Some((_, release)) = latest {
        for asset in &release.assets {
            let Some((id, v)) = asset
                .name
                .strip_prefix("amp-verse-addon-")
                .and_then(|n| n.strip_suffix(".apk"))
                .and_then(|n| n.split_once('-'))
            else {
                continue;
            };
            let name = match id {
                "bookshelf" => "Bookshelf",
                "podcasts" => "Podcasts",
                "dj" => "DJ",
                "cast" => "Cast",
                "remote" => "Remote",
                "lab" => "Labs",
                "downloader" => "Downloader",
                _ => continue,
            };
            if !(1..=MAX_INSTALLER).contains(&asset.size)
                || release::version(v).is_err()
                || rows.iter().any(|r: &Value| r["id"] == id)
            {
                continue;
            }
            rows.push(
                json!({"id":id,"name":name,"version":v.trim_start_matches('v'),"size":asset.size,
                "apk_url":format!("{BASE}/{}/{}",release.tag_name,asset.name),
                "installed":installed.iter().any(|row|row["id"]==id),
                "min_app":"2.0.0","provides":["engine"],"platforms":{},"permissions":[]}),
            );
        }
    }
    let warning = rows
        .is_empty()
        .then_some("No Android add-ons have been published yet.");
    json!({"addons":rows,"cached":false,"warning":warning})
}

fn addon_asset(releases: &[release::Release], id: &str) -> Result<Update, ApiError> {
    let catalog = apk_catalog(releases, &[]);
    let row = catalog["addons"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .ok_or_else(mismatch)?;
    let url = row["apk_url"].as_str().ok_or_else(mismatch)?;
    let (tag, name) = url
        .strip_prefix(BASE)
        .and_then(|u| u.strip_prefix('/'))
        .and_then(|u| u.split_once('/'))
        .ok_or_else(mismatch)?;
    let release = releases
        .iter()
        .find(|r| r.tag_name == tag && !r.draft)
        .ok_or_else(mismatch)?;
    let asset = release
        .assets
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(mismatch)?;
    let hash = asset
        .digest
        .as_deref()
        .and_then(|h| h.strip_prefix("sha256:"))
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(mismatch)?;
    Ok(Update {
        tag: tag.into(),
        name: name.into(),
        size: asset.size,
        sha256: hash.to_ascii_lowercase(),
        notes: String::new(),
    })
}
pub async fn android_addon(ctx: &Ctx, id: &str) -> Result<Installer, ApiError> {
    let update = addon_asset(&releases().await?, id)?;
    download(ctx, update, &|stage, received, total| {
        ctx.announce(
            "addons.progress",
            json!({"id":id,"stage":stage,"received":received,"total":total}),
        );
    })
    .await
}

pub struct Installer {
    file: tempfile::TempPath,
    update: Update,
}
impl Installer {
    pub fn tag(&self) -> &str {
        &self.update.tag
    }
    #[cfg(target_os = "android")]
    pub fn stage_android(self, dir: &std::path::Path) -> Result<std::path::PathBuf, ApiError> {
        self.verify()?;
        std::fs::create_dir_all(dir).map_err(disk)?;
        let dest = dir.join("pending.apk");
        self.file
            .persist(&dest)
            .map_err(|_| fail("Cannot stage Android update."))?;
        Ok(dest)
    }
    fn verify(&self) -> Result<(), ApiError> {
        let mut file = std::fs::File::open(&self.file).map_err(disk)?;
        if file.metadata().map_err(disk)?.len() != self.update.size {
            return Err(mismatch());
        }
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).map_err(disk)?;
        if format!("{:x}", hash.finalize()) != self.update.sha256 {
            return Err(mismatch());
        }
        Ok(())
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub fn launch(self) -> Result<(), ApiError> {
        use std::os::windows::fs::OpenOptionsExt;
        let _guard = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&self.file)
            .map_err(disk)?;
        self.verify()?;
        let path: &std::path::Path = self.file.as_ref();
        amp_process::command(path)
            .args(["/UPDATE", "/P", "/R"])
            .spawn()
            .map_err(|_| fail("Windows could not launch the installer."))?;
        Ok(())
    }
}
type Report<'a> = dyn Fn(&str, u64, Option<u64>) + Sync + 'a;

async fn download(ctx: &Ctx, update: Update, report: &Report<'_>) -> Result<Installer, ApiError> {
    let response = get(&format!("{BASE}/{}/{}", update.tag, update.name), 300).await?;
    receive(ctx, update, response, report).await
}

async fn receive(
    ctx: &Ctx,
    update: Update,
    mut response: reqwest::Response,
    report: &Report<'_>,
) -> Result<Installer, ApiError> {
    let total = response.content_length();
    if total.is_some_and(|n| n != update.size) {
        return Err(mismatch());
    }
    report("download", 0, total);
    let dir = ctx.data_dir().join("downloads");
    tokio::fs::create_dir_all(&dir).await.map_err(disk)?;
    let (file, path) = tempfile::Builder::new()
        .prefix("amp-update-")
        .suffix(if cfg!(target_os = "android") {
            ".apk"
        } else {
            ".exe"
        })
        .tempfile_in(dir)
        .map_err(disk)?
        .into_parts();
    let mut file = tokio::fs::File::from_std(file);
    let mut received = 0;
    let mut previous = std::time::Instant::now();
    while let Some(bytes) = response.chunk().await.map_err(network)? {
        received += bytes.len() as u64;
        if received > update.size {
            return Err(mismatch());
        }
        file.write_all(&bytes).await.map_err(disk)?;
        if received == bytes.len() as u64
            || previous.elapsed() >= Duration::from_millis(80)
            || received == update.size
        {
            report("download", received, total);
            previous = std::time::Instant::now();
        }
    }
    file.flush().await.map_err(disk)?;
    drop(file);
    report("verify", received, total);
    let installer = Installer { file: path, update };
    installer.verify()?;
    report("install", received, total);
    Ok(installer)
}

type Handoff = dyn Fn(Installer) -> Result<(), ApiError> + Send + Sync;

pub struct Updater {
    installed: &'static str,
    edition: Edition,
    available: Option<Update>,
    handoff: Arc<Handoff>,
    progress: Arc<Mutex<Value>>,
    transfer: Option<tokio::task::JoinHandle<()>>,
}
impl Updater {
    pub fn new(
        installed: &'static str,
        lite: bool,
        handoff: impl Fn(Installer) -> Result<(), ApiError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            installed,
            edition: lite.into(),
            available: None,
            handoff: Arc::new(handoff),
            progress: Default::default(),
            transfer: None,
        }
    }
    pub fn server(
        installed: &'static str,
        handoff: impl Fn(Installer) -> Result<(), ApiError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            edition: Edition::Server,
            ..Self::new(installed, false, handoff)
        }
    }
    async fn run(&mut self, req: Request, ctx: &Ctx) -> Result<Value, ApiError> {
        let mut settings = ctx.settings().get();
        let default = if self.installed.contains('-') {
            "alpha"
        } else {
            "stable"
        };
        let channel = settings["channel"].as_str().unwrap_or(default);
        let progress = self.progress.lock().unwrap().clone();
        if req.method != "status" && self.transfer.as_ref().is_some_and(|t| !t.is_finished()) {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "An update is already in progress.",
            ));
        }
        match req.method.as_str() {
            "status" => Ok(
                json!({"installed":self.installed,"channel":channel,"available":self.available,"edition":self.edition,"progress":progress}),
            ),
            "set_channel" => {
                if !matches!(req.params["channel"].as_str(), Some("alpha" | "stable"))
                    || !settings.is_object()
                {
                    return Err(bad());
                }
                #[cfg(target_os = "android")]
                APK_UPDATES.lock().unwrap().clear();
                settings["channel"] = req.params["channel"].clone();
                ctx.settings().set(settings)?;
                self.available = None;
                *self.progress.lock().unwrap() = Value::Null;
                Ok(Value::Null)
            }
            "check" => {
                self.available = None;
                *self.progress.lock().unwrap() = Value::Null;
                self.available = check(self.installed, self.edition, channel == "alpha").await?;
                if let Some(update) = &self.available {
                    ctx.announce("updater.available", update);
                }
                Ok(json!(self.available))
            }
            "install" => {
                if progress["stage"] == "handoff" {
                    return Err(ApiError::new(
                        ErrorCode::Busy,
                        "Finish the pending installation first.",
                    ));
                }
                let update = self
                    .available
                    .as_ref()
                    .filter(|u| Some(u.tag.as_str()) == req.params["tag"].as_str())
                    .ok_or_else(bad)?
                    .clone();
                if matches!(self.edition, Edition::Server) && !cfg!(windows) {
                    return Err(fail(
                        "Install the Linux server archive manually from GitHub Releases.",
                    ));
                }
                let events = ctx.clone();
                let handoff = self.handoff.clone();
                let snapshot = self.progress.clone();
                let tag = update.tag.clone();
                let report = move |stage: &str,
                                   received: u64,
                                   total: Option<u64>,
                                   error: Option<&str>| {
                    let pct = total.map(|size| 100 * received / size);
                    let event = json!({"tag":tag,"stage":stage,"received":received,"total":total,"pct":pct,"error":error});
                    *snapshot.lock().unwrap() = event.clone();
                    events.announce("updater.progress", event);
                };
                report("download", 0, None, None);
                let ctx = ctx.clone();
                let install = async move {
                    let size = update.size;
                    let result = match download(&ctx, update, &|stage, n, total| {
                        report(stage, n, total, None)
                    })
                    .await
                    {
                        Ok(file) => tokio::task::spawn_blocking(move || handoff(file))
                            .await
                            .unwrap_or_else(|_| {
                                Err(fail("Could not start the installer. Try again."))
                            }),
                        Err(e) => Err(e),
                    };
                    match &result {
                        Ok(()) => report("handoff", size, Some(size), None),
                        Err(e) => report("failed", 0, None, Some(&e.message)),
                    }
                    result
                };
                // Manager must be able to query status while the serialized engine downloads.
                if req.params["background"] == true {
                    self.transfer = Some(tokio::spawn(async move {
                        let _ = install.await;
                    }));
                    Ok(json!({"started":true}))
                } else {
                    install.await?;
                    self.available = None;
                    Ok(Value::Null)
                }
            }
            _ => Err(bad()),
        }
    }
}
#[async_trait::async_trait]
impl Engine for Updater {
    fn manifest(&self) -> Manifest {
        let methods = ["status", "set_channel", "check", "install"]
            .into_iter()
            .map(|name| {
                let mut m = MethodSpec::local(name);
                m.allowed.push(OriginKind::Engine);
                m.timeout_ms = match name {
                    "install" => 330000,
                    "check" => 25000,
                    _ => 5000,
                };
                m
            })
            .collect();
        Manifest {
            id: "updater".parse().unwrap(),
            module: Some("addons".parse().unwrap()),
            version: env!("CARGO_PKG_VERSION").into(),
            methods,
            topics: vec!["updater.available".into(), "updater.progress".into()],
            topic_permissions: Default::default(),
            depends_on: vec![],
        }
    }
    async fn start(&mut self, _: Ctx) -> Result<(), ApiError> {
        Ok(())
    }
    async fn handle(&mut self, req: Request, ctx: &Ctx) -> Outcome {
        if !matches!(&req.origin, Origin::LocalUi)
            && !matches!(&req.origin,Origin::Engine{engine} if engine.as_str()=="addons")
        {
            return Outcome::error(
                ErrorCode::Denied,
                "Only Manage add-ons can manage app updates.",
            );
        }
        match self.run(req, ctx).await {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Error(e),
        }
    }
    async fn stop(&mut self) {
        if let Some(task) = self.transfer.take() {
            task.abort();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn transfer_reports_bytes_before_verification_and_drops_bad_files() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let ctx = Arc::new(FakeCore::default()).ctx("updater".parse().unwrap(), dir.path().into());
        let update = Update {
            tag: "v2.0.0-alpha.76".into(),
            name: "fixture.exe".into(),
            size: 4,
            sha256: format!("{:x}", Sha256::digest(b"test")),
            notes: String::new(),
        };
        for (body, valid, known) in [
            ("test", true, true),
            ("best", false, true),
            ("te", false, true),
            ("test", true, false),
        ] {
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let endpoint = format!("http://{}", server.local_addr().unwrap());
            let serving = std::thread::spawn(move || {
                let (mut socket, _) = server.accept().unwrap();
                let _ = socket.read(&mut [0; 1024]).unwrap();
                let length = if known { "Content-Length: 4\r\n" } else { "" };
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\n{length}\r\n{}",
                    &body[..2]
                )
                .unwrap();
                std::thread::sleep(Duration::from_millis(110));
                socket.write_all(&body.as_bytes()[2..]).unwrap();
            });
            let response = reqwest::Client::builder()
                .no_proxy()
                .build()
                .unwrap()
                .get(endpoint)
                .send()
                .await
                .unwrap();
            let events = Mutex::new(Vec::new());
            let result = receive(&ctx, update.clone(), response, &|stage, n, total| {
                events.lock().unwrap().push((stage.to_owned(), n, total));
            })
            .await;
            serving.join().unwrap();
            let events = events.into_inner().unwrap();
            assert!(events.contains(&("download".into(), 2, known.then_some(4))));
            assert_eq!(
                events.iter().any(|(stage, _, _)| stage == "verify"),
                body.len() == 4
            );
            assert_eq!(events.iter().any(|(stage, _, _)| stage == "install"), valid);
            assert_eq!(result.is_ok(), valid);
            drop(result);
            assert_eq!(
                std::fs::read_dir(ctx.data_dir().join("downloads"))
                    .unwrap()
                    .count(),
                0
            );
        }
    }

    #[tokio::test]
    async fn status_can_resume_a_busy_download_and_duplicate_requests_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Arc::new(FakeCore::default()).ctx("updater".parse().unwrap(), dir.path().into());
        let mut updater = Updater::new("2.0.0-alpha.75", false, |_| panic!("unexpected installer"));
        let request = |method: &str| Request {
            id: 1,
            engine: "updater".parse().unwrap(),
            origin: Origin::LocalUi,
            method: method.into(),
            params: json!({"background":true,"tag":"v2.0.0-alpha.76"}),
        };
        updater.transfer = Some(tokio::spawn(std::future::pending()));
        *updater.progress.lock().unwrap() = json!({"stage":"download","received":12,"total":24});
        let status = updater.run(request("status"), &ctx).await.unwrap();
        assert_eq!(status["progress"]["received"], 12);
        for action in ["install", "set_channel", "check"] {
            assert!(
                matches!(updater.run(request(action), &ctx).await, Err(e) if e.code == ErrorCode::Busy)
            );
        }
        updater.stop().await;
    }

    #[test]
    fn android_catalog_accepts_only_official_apks_on_latest_release() {
        assert_eq!(
            apk_catalog(&[], &[])["warning"],
            "No Android add-ons have been published yet."
        );
        let r = release::Release {
            tag_name: "v2.0.0-alpha.20".into(),
            draft: false,
            prerelease: true,
            body: None,
            assets: [
                "lab-v2.0.0-alpha.20.apk",
                "bookshelf-v2.0.0-alpha.20.apk",
                "dj-1.0.0-unsigned.apk",
                "lab-../../file.apk",
                "other-1.0.0.apk",
            ]
            .map(|name| release::Asset {
                name: format!("amp-verse-addon-{name}"),
                size: 123,
                digest: None,
            })
            .to_vec(),
        };
        assert!(addon_asset(std::slice::from_ref(&r), "lab").is_err());
        let mut r = r;
        r.assets[0].digest = Some(format!("sha256:{}", "a".repeat(64)));
        assert!(addon_asset(std::slice::from_ref(&r), "lab").is_ok());
        for id in ["lab.filters", "dj.ai", "other", "../lab"] {
            assert!(addon_asset(std::slice::from_ref(&r), id).is_err());
        }
        let versions = android_versions(std::slice::from_ref(&r), true);
        assert_eq!(
            versions,
            vec![("lab".to_string(), "2.0.0-alpha.20".to_string())]
        );
        assert!(android_versions(std::slice::from_ref(&r), false).is_empty());
        for (current, ready) in [
            ("2.0.0-alpha.9", true),
            ("2.0.0-alpha.20", false),
            ("2.0.0-alpha.21", false),
            ("bad", false),
        ] {
            let mut rows = [
                json!({"id":"lab","official":true,"version":current,"state":"stopped","enabled":false}),
            ];
            mark_updates(&mut rows, &versions);
            assert_eq!(rows[0]["state"] == "update_ready", ready);
            assert_eq!(rows[0]["update"]["version"] == "2.0.0-alpha.20", ready);
            assert_eq!(rows[0]["enabled"], false);
        }
        let result = apk_catalog(&[r], &[json!({"id":"lab"})]);
        let rows = result["addons"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["id"], "bookshelf");
        assert_eq!(rows[1]["name"], "Bookshelf");
        assert_eq!(rows[0]["installed"], true);
        assert_eq!(
            rows[0]["apk_url"],
            format!("{BASE}/v2.0.0-alpha.20/amp-verse-addon-lab-v2.0.0-alpha.20.apk")
        );
    }
    #[tokio::test]
    async fn manager_routes_only_local_app_commands() {
        let dir = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("addons".parse().unwrap(), dir.path().into());
        let mut req = Request {
            id: 1,
            engine: "addons".parse().unwrap(),
            origin: Origin::LocalUi,
            method: "update".into(),
            params: json!({"tag":"v2.0.0-alpha.18"}),
        };
        assert!(app_updates::route(&req, &ctx).await.is_none());
        for method in app_updates::methods() {
            req.method = method.name;
            let _ = app_updates::route(&req, &ctx).await.unwrap();
            let calls = core.calls.lock().unwrap();
            let call = calls.last().unwrap();
            assert_eq!(call.engine.as_str(), "updater");
            assert_eq!(call.method, req.method.strip_prefix("app_").unwrap());
            assert_eq!(call.params, req.params);
        }
        req.origin = Origin::Guest {
            session: "test".into(),
        };
        assert!(
            matches!(app_updates::route(&req,&ctx).await,Some(Outcome::Error(e)) if e.code==ErrorCode::Denied)
        );
        assert_eq!(core.calls.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn channel_and_install_gate() {
        let dir = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("updater".parse().unwrap(), dir.path().into());
        let mut updater = Updater::new("2.0.0-alpha.15", true, |_| panic!("unexpected installer"));
        assert!(
            updater
                .manifest()
                .methods
                .iter()
                .all(|m| m.allowed == [OriginKind::LocalUi, OriginKind::Engine])
        );
        let req = |method: &str, params| Request {
            id: 1,
            engine: "updater".parse().unwrap(),
            origin: Origin::LocalUi,
            method: method.into(),
            params,
        };
        let mut other = req("status", json!({}));
        other.origin = Origin::Engine {
            engine: "demo".parse().unwrap(),
        };
        assert!(
            matches!(updater.handle(other.clone(),&ctx).await,Outcome::Error(e) if e.code==ErrorCode::Denied)
        );
        other.origin = Origin::Engine {
            engine: "addons".parse().unwrap(),
        };
        let mut server = Updater::server("2.0.0-alpha.39", |_| panic!("unexpected installer"));
        assert!(
            matches!(server.handle(other.clone(), &ctx).await, Outcome::Ok(status) if status["edition"]=="server" && status["channel"]=="alpha")
        );
        assert!(matches!(updater.handle(other, &ctx).await, Outcome::Ok(_)));
        updater
            .run(req("set_channel", json!({"channel":"stable"})), &ctx)
            .await
            .unwrap();
        let status = updater.run(req("status", json!({})), &ctx).await.unwrap();
        assert_eq!(status["channel"], "stable");
        assert_eq!(status["edition"], "lite");
        assert!(
            updater
                .run(
                    req(
                        "install",
                        json!({"tag":"v2.0.0-alpha.16","url":"file:///invalid"})
                    ),
                    &ctx
                )
                .await
                .is_err()
        );
    }

    #[tokio::test]
    #[ignore = "downloads both public release assets without executing them"]
    async fn published_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("updater".parse().unwrap(), dir.path().into());
        for lite in [false, true] {
            let update = check("2.0.0-alpha.1", lite.into(), true)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(update.name.contains("-Lite-"), lite);
            let installer = download(&ctx, update, &|_, _, _| {}).await.unwrap();
            installer.verify().unwrap();
            let path = installer.file.to_path_buf();
            drop(installer);
            assert!(!path.exists());
        }
    }

    #[test]
    fn reject_tampered_and_truncated_files() {
        let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let installer = Installer {
            file,
            update: Update {
                size: 4,
                sha256: format!("{:x}", Sha256::digest(b"test")),
                tag: String::new(),
                name: String::new(),
                notes: String::new(),
            },
        };
        for data in ["test", "best", "tes"] {
            std::fs::write(&installer.file, data).unwrap();
            assert_eq!(installer.verify().is_ok(), data == "test");
        }
    }
}
