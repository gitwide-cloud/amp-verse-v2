use crate::{archive, package::Package};
use amp_api::EngineId;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::ErrorKind,
    path::Path,
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Installed {
    #[serde(default)]
    pub warnings: Vec<String>,
    pub approved: serde_json::Value,
    pub version: String,
    pub grants: BTreeSet<String>,
    // Legacy "install and turn on" granted every request. Those entries do not
    // establish that the user specifically chose transcript sharing.
    #[serde(default)]
    pub transcript_consent: bool,
    pub enabled: bool,
    pub source: String,
}
pub(crate) type Registry = BTreeMap<EngineId, Installed>;
const IO: &str = "Cannot update the add-on registry";

fn directory(path: &Path) -> Result<(), &'static str> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(path).map_err(|_| IO)?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(IO);
                }
            }
            if !meta.is_dir() {
                return Err(IO);
            }
            Ok(())
        }
        Err(_) => Err(IO),
    }
}

fn read(path: &Path) -> Result<Registry, &'static str> {
    match File::open(path) {
        Ok(file) => {
            let mut records: Registry =
                serde_json::from_reader(file).map_err(|_| "Cannot read the add-on registry")?;
            for (id, item) in &mut records {
                let permission = crate::permissions::TRANSCRIPT;
                item.transcript_consent &= id.as_str() == "bookshelf"
                    && item.source == "official"
                    && item.grants.contains(permission)
                    && item.approved["permissions"]
                        .as_array()
                        .is_some_and(|requests| requests.iter().any(|p| p["name"] == permission));
                if !item.transcript_consent {
                    item.grants.remove(permission);
                }
            }
            Ok(records)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Registry::new()),
        Err(_) => Err(IO),
    }
}

fn lock(root: &Path) -> Result<File, &'static str> {
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("registry.lock"))
        .map_err(|_| IO)?;
    lock.try_lock()
        .map_err(|_| "Another add-on change is in progress")?;
    Ok(lock)
}

pub(crate) fn load(profile: &Path) -> Result<Registry, &'static str> {
    read(&profile.join("addons/registry.json"))
}

#[cfg(not(target_os = "android"))]
pub(crate) fn change(
    profile: &Path,
    id: &EngineId,
    version: &str,
    edit: impl FnOnce(&mut Installed),
) -> Result<Installed, &'static str> {
    let root = profile.join("addons");
    let _lock = lock(&root)?;
    let mut registry = load(profile)?;
    let installed = registry
        .get_mut(id)
        .filter(|r| r.version == version)
        .ok_or("The installed version changed")?;
    edit(installed);
    let result = installed.clone();
    publish_registry(save(&root, &registry)?, &root.join("registry.json")).map_err(|_| IO)?;
    Ok(result)
}

fn save(root: &Path, registry: &Registry) -> Result<tempfile::NamedTempFile, &'static str> {
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(|_| IO)?;
    serde_json::to_writer(&mut temp, registry).map_err(|_| IO)?;
    temp.as_file().sync_all().map_err(|_| IO)?;
    Ok(temp)
}

// Windows file scanners and SMB can briefly hold a handle without delete sharing.
// Keep the registry lock and retry only the atomic replacement of the same saved file.
fn publish_registry(
    mut file: tempfile::NamedTempFile,
    path: &Path,
) -> Result<File, tempfile::PersistError> {
    let mut attempts = 0;
    loop {
        match file.persist(path) {
            Err(error)
                if cfg!(windows)
                    && attempts < 4
                    && matches!(error.error.raw_os_error(), Some(5 | 32 | 33)) =>
            {
                file = error.file;
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

/// The manager checks dependencies before committing the same verified package.
pub fn import(
    profile: &Path,
    archive_path: &Path,
    check: impl FnOnce(&Package) -> Result<(), &'static str>,
) -> Result<Package, &'static str> {
    let root = profile.join("addons");
    directory(&root)?;
    let (package, staged) = archive::stage(archive_path, &root)?;
    check(&package)?;
    commit(profile, package, staged)
}

pub(crate) fn commit(
    profile: &Path,
    package: Package,
    staged: tempfile::TempDir,
) -> Result<Package, &'static str> {
    let root = profile.join("addons");
    directory(&root)?;
    let community = package.id.is_community();
    let _lock = lock(&root)?;
    let path = root.join("registry.json");
    let mut registry = read(&path)?;
    let mut grants = BTreeSet::new();
    if let Some(old) = registry.get(&package.id) {
        if !community || old.source != "community" {
            return Err("Cannot replace an official add-on");
        }
        if old.enabled {
            return Err("Disable the add-on before importing an update");
        }
        let version = Version::parse(&package.version).map_err(|_| IO)?;
        if !version
            .cmp_precedence(&Version::parse(&old.version).map_err(|_| IO)?)
            .is_gt()
        {
            return Err("This add-on is already installed at this version or newer");
        }
        grants = old.grants.clone();
        grants.retain(|g| package.permissions.iter().any(|p| p.name == *g));
    }
    let home = root.join(package.id.as_str());
    directory(&home)?;
    directory(&home.join("data"))?;
    let target = home.join(&package.version);
    if target.try_exists().map_err(|_| IO)? {
        return Err("This version folder already exists");
    }
    registry.insert(
        package.id.clone(),
        Installed {
            warnings: package.warnings.clone(),
            approved: serde_json::from_reader(
                File::open(staged.path().join("addon.json")).map_err(|_| IO)?,
            )
            .map_err(|_| IO)?,
            version: package.version.clone(),
            enabled: false,
            transcript_consent: false,
            source: if community { "community" } else { "official" }.into(),
            grants,
        },
    );
    let temp = save(&root, &registry)?;
    fs::rename(staged.path(), &target).map_err(|_| IO)?;
    if publish_registry(temp, &path).is_err() {
        fs::rename(target, staged.path())
            .map_err(|_| "Registry unchanged. A staged version needs cleanup.")?;
        return Err(IO);
    }
    Ok(package)
}

#[cfg(not(target_os = "android"))]
pub(crate) fn uninstall(
    profile: &Path,
    id: &EngineId,
    version: &str,
    keep_data: bool,
) -> Result<(), &'static str> {
    if !id.is_community() && !crate::catalog::official_id(id.as_str()) {
        return Err("Built-in engines cannot be removed");
    }
    let root = profile.join("addons");
    directory(&root)?;
    let _lock = lock(&root)?;
    let mut registry = load(profile)?;
    let old = registry.remove(id).ok_or("Add-on is not installed")?;
    if old.version != version
        || old.source
            != if id.is_community() {
                "community"
            } else {
                "official"
            }
        || old.enabled
    {
        return Err("Disable this version before removal");
    }
    let home = root.join(id.as_str());
    directory(&home)?;
    if keep_data {
        directory(&home.join("data"))?;
    }
    let temp = save(&root, &registry)?;
    let bin = tempfile::Builder::new()
        .suffix(".removing")
        .tempdir_in(&root)
        .map_err(|_| IO)?;
    let retired = bin.path().join("versions");
    fs::rename(&home, &retired).map_err(|_| IO)?;
    let preserve = keep_data;
    let commit = || -> std::io::Result<()> {
        if preserve {
            fs::create_dir(&home)?;
            fs::rename(retired.join("data"), home.join("data"))?;
        }
        publish_registry(temp, &root.join("registry.json"))?;
        Ok(())
    };
    if commit().is_err() {
        let rollback = || -> std::io::Result<()> {
            if preserve && home.exists() {
                if home.join("data").exists() {
                    fs::rename(home.join("data"), retired.join("data"))?;
                }
                fs::remove_dir(&home)?;
            }
            fs::rename(&retired, &home)
        };
        if rollback().is_err() {
            let _ = bin.keep();
            return Err("Removal failed. The add-on is retained in a recovery directory.");
        }
        return Err(IO);
    }
    bin.close()
        .map_err(|_| "Uninstalled, but some files could not be cleaned up")
}

#[cfg(not(target_os = "android"))]
pub(crate) struct Update {
    _lock: File,
    pub item: Installed,
    registry: Option<tempfile::NamedTempFile>,
    path: std::path::PathBuf,
    candidate: std::path::PathBuf,
    staging: tempfile::TempDir,
}

#[cfg(not(target_os = "android"))]
impl Update {
    pub fn prepare(
        profile: &Path,
        old: &Installed,
        p: &Package,
        staging: tempfile::TempDir,
    ) -> Result<Self, &'static str> {
        if old.source != "official" || !crate::catalog::official_id(p.id.as_str()) {
            return Err("Only official packages support catalog updates");
        }
        let next = Version::parse(&p.version).map_err(|_| IO)?;
        if !next
            .cmp_precedence(&Version::parse(&old.version).map_err(|_| IO)?)
            .is_gt()
        {
            return Err("This add-on is already installed at this version or newer");
        }
        let root = profile.join("addons");
        directory(&root)?;
        let guard = lock(&root)?;
        let path = root.join("registry.json");
        let mut records = read(&path)?;
        if records.get(&p.id) != Some(old) {
            return Err("The installed add-on changed. Check again.");
        }
        let home = root.join(p.id.as_str());
        directory(&home)?;
        directory(&home.join("data"))?;
        let candidate = home.join(&p.version);
        if candidate.try_exists().map_err(|_| IO)? {
            return Err("This version folder already exists");
        }
        let mut item = old.clone();
        item.version = p.version.clone();
        item.warnings.clone_from(&p.warnings);
        item.approved =
            serde_json::from_reader(File::open(staging.path().join("addon.json")).map_err(|_| IO)?)
                .map_err(|_| IO)?;
        // A stale registry entry must never authorize a newly requested permission.
        item.grants.retain(|g| {
            old.approved["permissions"]
                .as_array()
                .is_some_and(|requests| {
                    requests
                        .iter()
                        .any(|r| r["name"].as_str() == Some(g.as_str()))
                })
                && p.permissions.iter().any(|r| &r.name == g)
        });
        item.transcript_consent &= item.grants.contains(crate::permissions::TRANSCRIPT);
        records.insert(p.id.clone(), item.clone());
        let registry = Some(save(&root, &records)?);
        fs::rename(staging.path(), &candidate).map_err(|_| IO)?;
        Ok(Self {
            _lock: guard,
            item,
            registry,
            path,
            candidate,
            staging,
        })
    }
    pub fn publish(&mut self) -> Result<(), &'static str> {
        let file = self.registry.take().ok_or(IO)?;
        if let Err(error) = publish_registry(file, &self.path) {
            self.registry = Some(error.file);
            return Err(IO);
        }
        Ok(())
    }
}

#[cfg(not(target_os = "android"))]
impl Drop for Update {
    fn drop(&mut self) {
        // The old registry and version stay authoritative until the handshake succeeds.
        if self.registry.is_some() {
            let _ = fs::rename(&self.candidate, self.staging.path());
        }
    }
}

#[cfg(all(test, not(target_os = "android")))]
#[test]
fn podcast_transcript_grant_requires_a_separate_choice_after_upgrade() {
    use amp_engine_sdk::podcast_cues::PERMISSION;
    let root = tempfile::tempdir().unwrap();
    let profile = root.path();
    let id: EngineId = "bookshelf".parse().unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../../../addons/bookshelf/addon.json")).unwrap();
    let stage = |m: &serde_json::Value| {
        let temp = tempfile::tempdir_in(profile).unwrap();
        fs::write(
            temp.path().join("addon.json"),
            serde_json::to_vec(m).unwrap(),
        )
        .unwrap();
        temp
    };
    let mut prior = manifest.clone();
    prior["permissions"]
        .as_array_mut()
        .unwrap()
        .retain(|p| p["name"] != PERMISSION);
    prior["version"] = "1.0.0".into();
    commit(
        profile,
        serde_json::from_value(prior.clone()).unwrap(),
        stage(&prior),
    )
    .unwrap();
    assert!(load(profile).unwrap()[&id].grants.is_empty());
    change(profile, &id, "1.0.0", |r| {
        r.grants.insert("player.control".into());
        // Even an inconsistent legacy registry cannot opt in by approving an update.
        r.grants.insert(PERMISSION.into());
    })
    .unwrap();
    for (version, expected) in [("2.0.0", false), ("2.0.1", true), ("2.0.2", false)] {
        manifest["version"] = version.into();
        let p: Package = serde_json::from_value(manifest.clone()).unwrap();
        let old = &load(profile).unwrap()[&id];
        let mut update = Update::prepare(profile, old, &p, stage(&manifest)).unwrap();
        assert_eq!(update.item.grants.contains(PERMISSION), expected);
        update.publish().unwrap();
        drop(update);
        let installed = &load(profile).unwrap()[&id];
        assert_eq!(installed.grants.contains(PERMISSION), expected);
        assert!(installed.grants.contains("player.control"));
        if version != "2.0.2" {
            change(profile, &id, version, |r| {
                r.transcript_consent = !expected;
                if expected {
                    r.grants.remove(PERMISSION);
                } else {
                    r.grants.insert(PERMISSION.into());
                }
            })
            .unwrap();
        }
    }
}
