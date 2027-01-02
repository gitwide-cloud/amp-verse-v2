use crate::{
    package::{MAX_PACKAGE, PLATFORMS},
    permissions,
};
use amp_engine_sdk::Ctx;
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Read, Seek, Write},
    path::Path,
    time::Duration,
};
use ts_rs::TS;

pub(crate) mod server;
const URL: &str = "https://github.com/gitwide-cloud/amp-verse-v2/releases/download";
const INDEX: &str = "addon-index/index.json";
const KEY: &str = include_str!("../../../../addons/index.pub");
const MAX_INDEX: usize = 2 * 1024 * 1024;
const MAX_SIG: usize = 4096;
const BAD: &str = "The add-on catalog could not be verified.";
const OFFLINE: &str = "The official add-on catalog is unreachable.";
const UNCONFIGURED: &str = "The official add-on signing key is not configured.";

#[derive(Serialize, Deserialize, TS)]
pub struct Asset {
    url: String,
    sha256: String,
}
#[derive(Serialize, Deserialize, TS)]
pub struct Entry {
    #[serde(default)]
    notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    icon_letter: Option<String>,
    id: String,
    name: String,
    version: String,
    min_app: String,
    provides: Vec<String>,
    permissions: Vec<String>,
    size: u64,
    platforms: BTreeMap<String, Asset>,
}
#[derive(Deserialize)]
struct Index {
    schema: u32,
    generated: String,
    addons: Vec<Entry>,
    // Separate from ZIP packages so an older client can still verify its catalog.
    #[serde(default)]
    windows_server: Option<Entry>,
}
#[derive(Serialize, TS)]
pub struct Catalog {
    addons: Vec<Entry>,
    cached: bool,
    warning: Option<String>,
}

pub(crate) fn official_id(id: &str) -> bool {
    matches!(
        id,
        "bookshelf"
            | "podcasts"
            | "lab"
            | "downloader"
            | "server"
            | "companion"
            | "video"
            | "signage"
            | "dj"
            | "cast"
            | "remote"
            | "discord"
    )
}

fn validate(bytes: &[u8]) -> Result<Vec<Entry>, &'static str> {
    let mut index: Index = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    if index.schema != 1 || index.generated.trim().is_empty() {
        return Err(BAD);
    }
    let mut ids = HashSet::new();
    if index.addons.iter().any(|entry| entry.id == "server") {
        return Err(BAD);
    }
    if let Some(server) = index.windows_server.take() {
        if server.id != "server"
            || server.name != "Server"
            || server.platforms.len() != 1
            || !server.platforms.contains_key("windows-x64")
            || server.permissions != ["net.lan", "files", "library.read"]
            || server.provides != ["server"]
        {
            return Err(BAD);
        }
        index.addons.push(server);
    }
    for item in &index.addons {
        let id = &item.id;
        let version = &item.version;
        if !ids.insert(id)
            || !official_id(id)
            || item
                .icon_letter
                .as_deref()
                .is_some_and(|v| !crate::package::valid_letter(v))
            || item.name.trim().is_empty()
            || item.size == 0
            || item.size > MAX_PACKAGE
            || item.platforms.is_empty()
            || semver::Version::parse(version).is_err()
            || semver::Version::parse(&item.min_app).is_err()
            || (id != "server"
                && item
                    .permissions
                    .iter()
                    .any(|p| permissions::label(p).is_none()))
        {
            return Err(BAD);
        }
        for (platform, asset) in &item.platforms {
            let expected = if id == "server" {
                format!("{URL}/v{version}/AMP-Verse-Server-v{version}-x64-setup.exe")
            } else {
                format!("{URL}/addon-{id}-v{version}/{id}-{version}-{platform}.ampaddon")
            };
            if !PLATFORMS.contains(&platform.as_str())
                || asset.url != expected
                || asset.sha256.len() != 64
                || !asset.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(BAD);
            }
        }
    }
    Ok(index.addons)
}

fn verified(key: &PublicKey, signature: &str, bytes: &[u8]) -> Result<Vec<Entry>, &'static str> {
    if bytes.len() > MAX_INDEX || signature.len() > MAX_SIG {
        return Err(BAD);
    }
    let sig = Signature::decode(signature).map_err(|_| BAD)?;
    key.verify(bytes, &sig, false).map_err(|_| BAD)?;
    validate(bytes)
}

async fn fetch(
    client: &reqwest::Client,
    suffix: &str,
    max: usize,
) -> Result<Vec<u8>, &'static str> {
    let mut r = client
        .get(format!("{URL}/{INDEX}{suffix}"))
        .send()
        .await
        .map_err(|_| OFFLINE)?;
    if !r.status().is_success() {
        return Err(OFFLINE);
    }
    let mut data = Vec::new();
    while let Some(chunk) = r.chunk().await.map_err(|_| OFFLINE)? {
        if chunk.len() > max - data.len() {
            return Err(BAD);
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

const MISMATCH: &str = "This add-on's files don't match";
const SAVE: &str = "Could not save the add-on download.";

struct Download {
    file: std::fs::File,
    hash: Sha256,
    size: u64,
}

impl Download {
    fn new() -> Result<Self, &'static str> {
        Ok(Self {
            file: tempfile::tempfile().map_err(|_| SAVE)?,
            hash: Sha256::new(),
            size: 0,
        })
    }
    fn append(&mut self, chunk: &[u8]) -> Result<(), &'static str> {
        if chunk.len() as u64 > MAX_PACKAGE - self.size {
            return Err(MISMATCH);
        }
        self.file.write_all(chunk).map_err(|_| SAVE)?;
        self.hash.update(chunk);
        self.size += chunk.len() as u64;
        Ok(())
    }
    fn finish(mut self, expected: &str) -> Result<std::fs::File, &'static str> {
        if self.size == 0 || !format!("{:x}", self.hash.finalize()).eq_ignore_ascii_case(expected) {
            return Err(MISMATCH);
        }
        self.file.rewind().map_err(|_| SAVE)?;
        Ok(self.file)
    }
}

impl Entry {
    fn matches(&self, p: &crate::package::Package, platform: &str) -> bool {
        self.id == p.id.as_str()
            && self.name == p.name
            && self.icon_letter == p.icon_letter
            && self.version == p.version
            && self.min_app == p.min_app
            && p.entry.contains_key(platform)
            && self.provides.len() == p.provides.len()
            && p.provides.iter().all(|kind| self.provides.contains(kind))
            && self.permissions.len() == p.permissions.len()
            && p.permissions
                .iter()
                .all(|permission| self.permissions.contains(&permission.name))
    }
}

fn progress(ctx: &Ctx, id: &str, stage: &str, pct: u64) {
    ctx.announce(
        "addons.progress",
        serde_json::json!({"id":id,"stage":stage,"pct":pct}),
    );
}

use crate::wire::PendingUpdate;
fn updates(
    entries: &[Entry],
    records: &crate::registry::Registry,
    platform: &str,
) -> BTreeMap<String, PendingUpdate> {
    entries
        .iter()
        .filter_map(|entry| {
            let id = amp_api::EngineId::new(&entry.id).ok()?;
            let installed = records.get(&id)?;
            if installed.source != "official" || !entry.platforms.contains_key(platform) {
                return None;
            }
            let current = semver::Version::parse(&installed.version).ok()?;
            let available = semver::Version::parse(&entry.version).ok()?;
            available.cmp_precedence(&current).is_gt().then(|| {
                let previous = installed.approved["permissions"].as_array();
                let new_permissions = entry
                    .permissions
                    .iter()
                    .filter(|name| {
                        !previous.is_some_and(|items| {
                            items
                                .iter()
                                .any(|p| p["name"].as_str() == Some(name.as_str()))
                        })
                    })
                    .cloned()
                    .collect();
                (
                    entry.id.clone(),
                    PendingUpdate {
                        version: entry.version.clone(),
                        notes: entry.notes.clone(),
                        new_permissions,
                    },
                )
            })
        })
        .collect()
}

pub(crate) fn ready(
    profile: &Path,
    records: &crate::registry::Registry,
) -> BTreeMap<String, PendingUpdate> {
    let (Ok(key), Ok(platform)) = (PublicKey::decode(KEY), crate::process::platform()) else {
        return BTreeMap::new();
    };
    cached(&key, &profile.join("addon-index.cache"))
        .map(|entries| updates(&entries, records, platform))
        .unwrap_or_default()
}

pub(crate) struct Reviewed {
    id: String,
    digest: String,
    file: std::fs::File,
}

impl Catalog {
    pub(crate) fn for_host(mut self, desktop: Option<&str>) -> Self {
        self.addons.retain(|item| item.id != "server");
        if let Some(version) = desktop {
            self.addons.push(server::entry(version));
        }
        self
    }

    fn notify(&self, profile: &Path, ctx: &Ctx, previous: BTreeMap<String, PendingUpdate>) {
        // list() uses only the last persisted, verified catalog. A failed refresh
        // must neither reannounce stale entries nor announce unsaved versions.
        if self.warning.is_some() || self.cached {
            return;
        }
        if let (Ok(records), Ok(platform)) =
            (crate::registry::load(profile), crate::process::platform())
        {
            let current = updates(&self.addons, &records, platform);
            for id in previous.keys().filter(|id| !current.contains_key(*id)) {
                ctx.announce("addons.changed", serde_json::json!({"id":id}));
            }
            for (id, update) in current {
                ctx.announce(
                    "addons.update_ready",
                    serde_json::json!({"id":id,"version":update.version}),
                );
                ctx.announce("addons.changed", serde_json::json!({"id":id}));
            }
        }
    }

    pub(crate) async fn stage(
        &self,
        id: &str,
        profile: &Path,
        ctx: &Ctx,
        reviewed: Option<Reviewed>,
    ) -> Result<(crate::package::Package, tempfile::TempDir), &'static str> {
        let entry = self.addons.iter().find(|e| e.id == id).ok_or(BAD)?;
        let platform = crate::process::platform()?;
        let file = match reviewed {
            Some(mut review) if review.id == id => {
                if entry
                    .platforms
                    .get(platform)
                    .is_none_or(|asset| asset.sha256 != review.digest)
                {
                    return Err("The package changed. Review it again before installing.");
                }
                review.file.rewind().map_err(|_| SAVE)?;
                review.file
            }
            _ => self.download(id, platform, Some(ctx)).await?,
        };
        progress(ctx, id, "unpack", 0);
        let expected = entry.id.clone();
        let parent = profile.to_owned();
        let (p, dir) = tokio::task::spawn_blocking(move || {
            crate::archive::stage_file(file, &parent, Some(&expected))
        })
        .await
        .map_err(|_| BAD)??;
        if !entry.matches(&p, platform) {
            return Err(MISMATCH);
        }
        progress(ctx, id, "unpack", 100);
        Ok((p, dir))
    }

    pub(crate) async fn inspect(
        &self,
        id: &str,
    ) -> Result<(crate::package::Package, Reviewed), &'static str> {
        let entry = self
            .addons
            .iter()
            .find(|e| e.id == id)
            .ok_or(if self.warning.is_some() {
                BAD
            } else {
                "This add-on is not in the catalog."
            })?;
        let platform = crate::process::platform()?;
        let file = self.download(id, platform, None).await?;
        let review = Reviewed {
            id: id.to_owned(),
            digest: entry.platforms.get(platform).ok_or(BAD)?.sha256.clone(),
            file: file.try_clone().map_err(|_| SAVE)?,
        };
        let expected = entry.id.clone();
        let package =
            tokio::task::spawn_blocking(move || crate::archive::inspect_verified(file, &expected))
                .await
                .map_err(|_| BAD)??;
        if !entry.matches(&package, platform) {
            return Err(MISMATCH);
        }
        Ok((package, review))
    }

    /// Only select URLs from the verified index. Keep the same open file for ZIP validation.
    async fn download(
        &self,
        id: &str,
        platform: &str,
        ctx: Option<&Ctx>,
    ) -> Result<std::fs::File, &'static str> {
        let asset = self
            .addons
            .iter()
            .find(|entry| entry.id == id)
            .and_then(|entry| entry.platforms.get(platform))
            .ok_or("This add-on is unavailable for this platform.")?;
        if let Some(ctx) = ctx {
            progress(ctx, id, "download", 0);
        }
        let mut response = client(Duration::from_secs(120))?
            .get(&asset.url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| OFFLINE)?;
        if response.content_length().is_some_and(|n| n > MAX_PACKAGE) {
            return Err(MISMATCH);
        }
        let total = response.content_length().filter(|n| *n > 0);
        let mut last = std::time::Instant::now();
        let mut download = Download::new()?;
        while let Some(chunk) = response.chunk().await.map_err(|_| OFFLINE)? {
            download.append(&chunk)?;
            if let Some(ctx) = ctx
                && (download.size == chunk.len() as u64
                    || last.elapsed() >= Duration::from_millis(80)
                    || total == Some(download.size))
            {
                let pct = total.map(|size| (100 * download.size / size).min(100));
                ctx.announce("addons.progress", serde_json::json!({
                    "id":id, "stage":"download", "pct":pct, "received":download.size, "total":total
                }));
                last = std::time::Instant::now();
            }
        }
        if let Some(ctx) = ctx {
            progress(ctx, id, "verify", 0);
        }
        let file = download.finish(&asset.sha256)?;
        if let Some(ctx) = ctx {
            progress(ctx, id, "verify", 100);
        }
        Ok(file)
    }
}

fn client(timeout: Duration) -> Result<reqwest::Client, &'static str> {
    reqwest::Client::builder()
        .https_only(true)
        .timeout(timeout)
        .user_agent("AMP-Verse-v2")
        .build()
        .map_err(|_| OFFLINE)
}

async fn refresh(key: &PublicKey, path: &Path) -> Result<Catalog, &'static str> {
    let client = client(Duration::from_secs(10))?;
    let bytes = fetch(&client, "", MAX_INDEX).await?;
    let signature =
        String::from_utf8(fetch(&client, ".minisig", MAX_SIG).await?).map_err(|_| BAD)?;
    let addons = verified(key, &signature, &bytes)?;
    // Keep signature and payload in one atomic replacement. Preserve the exact signed bytes.
    let save = || -> std::io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        file.write_all(signature.as_bytes())?;
        file.write_all(&[0])?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    };
    let warning = save()
        .err()
        .map(|_| "Could not save the verified catalog for offline use.".into());
    Ok(Catalog {
        addons,
        cached: false,
        warning,
    })
}

fn cached(key: &PublicKey, path: &Path) -> Option<Vec<Entry>> {
    let mut data = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take((MAX_INDEX + MAX_SIG + 2) as u64)
        .read_to_end(&mut data)
        .ok()?;
    let i = data.iter().position(|b| *b == 0)?;
    verified(key, std::str::from_utf8(&data[..i]).ok()?, &data[i + 1..]).ok()
}

const DAY: Duration = Duration::from_secs(86400);

fn remaining(age: Option<Duration>) -> Duration {
    DAY.saturating_sub(age.unwrap_or(DAY))
}

#[derive(Clone, Default)]
pub(crate) struct Checks(std::sync::Arc<std::sync::Mutex<serde_json::Value>>);

impl Checks {
    pub(crate) fn status(&self) -> serde_json::Value {
        self.0.lock().unwrap().clone()
    }
    fn record(&self, catalog: &Catalog, ctx: &Ctx) {
        let status = serde_json::json!({"cached":catalog.cached, "warning":catalog.warning});
        *self.0.lock().unwrap() = status.clone();
        ctx.announce("addons.catalog_status", status);
    }
    pub(crate) async fn check(&self, profile: &Path, ctx: &Ctx, desktop: Option<&str>) -> Catalog {
        let previous = crate::registry::load(profile)
            .map(|records| ready(profile, &records))
            .unwrap_or_default();
        let catalog = load(profile).await.for_host(desktop);
        self.record(&catalog, ctx);
        catalog.notify(profile, ctx, previous);
        catalog
    }
}

pub(crate) async fn daily(
    profile: std::path::PathBuf,
    ctx: Ctx,
    desktop: Option<&'static str>,
    checks: Checks,
) {
    let Ok(key) = PublicKey::decode(KEY) else {
        return;
    };
    let path = profile.join("addon-index.cache");
    loop {
        let age = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|time| time.elapsed().ok())
            .filter(|_| cached(&key, &path).is_some());
        let wait = remaining(age);
        if wait.is_zero() {
            // A failed refresh must not turn into a retry loop.
            checks.check(&profile, &ctx, desktop).await;
            tokio::time::sleep(DAY).await;
        } else {
            tokio::time::sleep(wait).await;
        }
    }
}

pub async fn load(profile: &Path) -> Catalog {
    load_with_key(profile, KEY).await
}

async fn load_with_key(profile: &Path, public_key: &str) -> Catalog {
    let path = profile.join("addon-index.cache");
    let Ok(key) = PublicKey::decode(public_key) else {
        return Catalog {
            addons: vec![],
            cached: false,
            warning: Some(UNCONFIGURED.into()),
        };
    };
    match refresh(&key, &path).await {
        Ok(c) => c,
        Err(reason) => {
            let old = cached(&key, &path);
            Catalog {
                cached: old.is_some(),
                addons: old.unwrap_or_default(),
                warning: Some(reason.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn updates_require_newer_official_build_for_this_platform() {
        let entry:Entry=serde_json::from_value(json!({"id":"lab","name":"Lab","version":"2.0.0-alpha.10","min_app":"2.0.0","provides":["engine"],"size":1,"permissions":[],"platforms":{"linux-x64":{"url":"fixture","sha256":"a".repeat(64)}}})).unwrap();
        let mut entries = [entry];
        entries[0].notes = "New filters".into();
        entries[0].permissions = vec!["library.read".into(), "player.read".into()];
        let id = amp_api::EngineId::new("lab").unwrap();
        let item:crate::registry::Installed=serde_json::from_value(json!({"approved":{"permissions":[{"name":"library.read"}]},"version":"2.0.0-alpha.9","enabled":false,"source":"official","grants":[]})).unwrap();
        let mut records = BTreeMap::from([(id.clone(), item)]);
        let pending = updates(&entries, &records, "linux-x64");
        assert_eq!(pending["lab"].notes, "New filters");
        assert_eq!(pending["lab"].new_permissions, ["player.read"]);
        assert_eq!(pending["lab"].version, "2.0.0-alpha.10");
        assert!(updates(&entries, &records, "windows-x64").is_empty());
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("addons")).unwrap();
        std::fs::write(
            dir.path().join("addons/registry.json"),
            serde_json::to_vec(&records).unwrap(),
        )
        .unwrap();
        let core = std::sync::Arc::new(amp_engine_sdk::FakeCore::default());
        let ctx = core.ctx("addons".parse().unwrap(), dir.path().to_owned());
        let mut copy: Entry = serde_json::from_value(json!(entries[0])).unwrap();
        let asset = copy.platforms.remove("linux-x64").unwrap();
        copy.platforms
            .insert(crate::process::platform().unwrap().into(), asset);
        let catalog = Catalog {
            addons: vec![copy],
            cached: false,
            warning: None,
        };
        catalog.notify(dir.path(), &ctx, BTreeMap::new());
        let events = core.events.lock().unwrap();
        assert_eq!(events[1].topic, "addons.changed");
        assert_eq!(events[1].data["id"], "lab");
        drop(events);
        let mut withdrawn = Catalog {
            addons: vec![],
            cached: true,
            warning: Some(OFFLINE.into()),
        };
        let checks = Checks::default();
        checks.record(&withdrawn, &ctx);
        assert_eq!(checks.status(), json!({"cached":true,"warning":OFFLINE}));
        withdrawn.notify(dir.path(), &ctx, updates(&entries, &records, "linux-x64"));
        assert_eq!(core.events.lock().unwrap().len(), 3);
        withdrawn.cached = false;
        withdrawn.warning = None;
        checks.record(&withdrawn, &ctx);
        assert_eq!(checks.status(), json!({"cached":false,"warning":null}));
        withdrawn.notify(dir.path(), &ctx, pending);
        let events = core.events.lock().unwrap();
        assert_eq!(events[3].topic, "addons.catalog_status");
        assert_eq!(events[4].topic, "addons.changed");
        assert_eq!(events[4].data["id"], "lab");
        records.get_mut(&id).unwrap().source = "community".into();
        assert!(updates(&entries, &records, "linux-x64").is_empty());
        let old = records.get_mut(&id).unwrap();
        old.source = "official".into();
        old.version = "2.0.0".into();
        assert!(updates(&entries, &records, "linux-x64").is_empty());
    }

    #[test]
    fn daily_refresh_respects_recent_manual_checks() {
        assert_eq!(remaining(None), Duration::ZERO);
        assert_eq!(remaining(Some(DAY)), Duration::ZERO);
        assert_eq!(remaining(Some(DAY * 2)), Duration::ZERO);
        assert_eq!(
            remaining(Some(DAY - Duration::from_secs(7))),
            Duration::from_secs(7)
        );
        assert_eq!(remaining(Some(Duration::ZERO)), DAY);
    }

    #[tokio::test]
    async fn missing_key_never_trusts_local_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("addon-index.cache");
        let data = b"unverified";
        std::fs::write(&path, data).unwrap();
        let result = load_with_key(dir.path(), "").await;
        assert_eq!(result.warning.as_deref(), Some(UNCONFIGURED));
        assert!(!result.cached && result.addons.is_empty());
        assert_eq!(std::fs::read(path).unwrap(), data);
    }

    #[test]
    fn verify_package_before_returning_file() {
        let expected = format!("{:x}", Sha256::digest(b"package"));
        for sample in [b"".as_slice(), b"pack", b"packagE"] {
            let mut d = Download::new().unwrap();
            d.append(sample).unwrap();
            assert_eq!(d.finish(&expected).unwrap_err(), MISMATCH);
        }
        let mut d = Download::new().unwrap();
        d.append(b"pack").unwrap();
        d.append(b"age").unwrap();
        let mut data = Vec::new();
        d.finish(&expected).unwrap().read_to_end(&mut data).unwrap();
        assert_eq!(data, b"package");
        let mut d = Download::new().unwrap();
        d.size = MAX_PACKAGE;
        assert_eq!(d.append(b"x"), Err(MISMATCH));
    }

    #[test]
    fn signed_identity_is_required_and_permissions_must_match() {
        let mut fixture = crate::package::tests::fixture();
        fixture["id"] = json!("lab");
        let bytes = serde_json::to_vec(&fixture).unwrap();
        assert!(crate::package::parse_community(&bytes).is_err());
        assert!(crate::package::parse_manifest(&bytes, Some("cast")).is_err());
        let mut p = crate::package::parse_manifest(&bytes, Some("lab")).unwrap();
        let entry: Entry = serde_json::from_value(json!({"id":"lab","name":"Sample","version":"1.0.0","min_app":"2.0.0","provides":["engine","screen.web"],"size":100,"platforms":{},"permissions":["player.read"]})).unwrap();
        assert!(entry.matches(&p, "linux-x64"));
        assert!(!entry.matches(&p, "windows-x64"));
        p.permissions[0].name = "player.control".into();
        assert!(!entry.matches(&p, "linux-x64"));
    }

    #[test]
    fn release_has_catalog_verification_key() {
        PublicKey::decode(KEY).expect("Invalid add-on catalog public key");
    }

    #[tokio::test]
    #[ignore = "uses the published GitHub catalog and downloads platform packages"]
    async fn published_catalog_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = load(dir.path()).await;
        assert!(catalog.warning.is_none(), "{:?}", catalog.warning);
        assert!(!catalog.addons.is_empty());
        let platform = crate::process::platform().unwrap();
        let mut checked = 0;
        for entry in &catalog.addons {
            if entry.id != "server" && entry.platforms.contains_key(platform) {
                let (_, review) = catalog
                    .inspect(&entry.id)
                    .await
                    .unwrap_or_else(|e| panic!("{}: {e}", entry.id));
                let fake = std::sync::Arc::new(amp_engine_sdk::FakeCore::default());
                let ctx = fake.ctx("addons".parse().unwrap(), dir.path().into());
                let (package, staged) = catalog
                    .stage(&entry.id, dir.path(), &ctx, Some(review))
                    .await
                    .unwrap();
                crate::registry::commit(dir.path(), package, staged).unwrap();
                println!("verified {}", entry.id);
                checked += 1;
            }
        }
        assert!(checked > 0);
        let key = PublicKey::decode(KEY).unwrap();
        assert_eq!(
            cached(&key, &dir.path().join("addon-index.cache"))
                .unwrap()
                .len(),
            catalog.addons.len()
        );
    }

    #[test]
    fn desktop_replaces_legacy_installer_with_embedded_server() {
        let installer = json!({"id":"server","name":"Server","version":"2.0.0","min_app":"2.0.0","permissions":["net.lan","files","library.read"],"provides":["server"],"size":123,"platforms":{"windows-x64":{"url":format!("{URL}/v2.0.0/AMP-Verse-Server-v2.0.0-x64-setup.exe"),"sha256":"b".repeat(64)}}});
        let sample = json!({"schema":1,"generated":"2026","addons":[],"windows_server":installer});
        let catalog = || Catalog {
            addons: validate(sample.to_string().as_bytes()).unwrap(),
            cached: false,
            warning: None,
        };
        assert!(catalog().for_host(None).addons.is_empty());
        let cards = catalog().for_host(Some("2.0.0-alpha.40")).addons;
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].version, "2.0.0-alpha.40");
        assert!(cards[0].platforms.is_empty());
        for field in [
            "/id",
            "/version",
            "/permissions/0",
            "/platforms/windows-x64/url",
            "/platforms/windows-x64/sha256",
        ] {
            let mut bad = sample.clone();
            *bad["windows_server"].pointer_mut(field).unwrap() = json!("incorrect");
            assert!(validate(bad.to_string().as_bytes()).is_err());
        }
        let mut bad = sample;
        bad["addons"] = json!([installer]);
        bad["windows_server"] = serde_json::Value::Null;
        assert!(validate(bad.to_string().as_bytes()).is_err());
    }

    #[test]
    fn restrict_catalog_assets() {
        let mut sample = json!({"schema":1,"generated":"2026-12-22T00:00:00Z","addons":[{"id":"lab","name":"Lab","version":"2.0.0","min_app":"2.0.0","permissions":["player.read"],"provides":["engine"],"size":100,"platforms":{"windows-x64":{"url":format!("{URL}/addon-lab-v2.0.0/lab-2.0.0-windows-x64.ampaddon"),"sha256":"a".repeat(64)}}}]});
        assert!(validate(sample.to_string().as_bytes()).is_ok());
        for path in [
            "/addons/0/platforms/windows-x64/url",
            "/addons/0/platforms/windows-x64/sha256",
            "/addons/0/id",
            "/addons/0/permissions/0",
            "/addons/0/version",
        ] {
            let mut bad = sample.clone();
            *bad.pointer_mut(path).unwrap() = json!("invalid");
            assert!(validate(bad.to_string().as_bytes()).is_err());
        }
        let duplicate = sample["addons"][0].clone();
        sample["addons"].as_array_mut().unwrap().push(duplicate);
        assert!(validate(sample.to_string().as_bytes()).is_err());
    }
}
