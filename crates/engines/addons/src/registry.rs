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

#[derive(Clone, Serialize, Deserialize)]
struct Installed {
    version: String,
    grants: BTreeSet<String>,
    enabled: bool,
    source: String,
}
type Registry = BTreeMap<EngineId, Installed>;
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
        Ok(file) => serde_json::from_reader(file).map_err(|_| "Cannot read the add-on registry"),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Registry::new()),
        Err(_) => Err(IO),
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
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("registry.lock"))
        .map_err(|_| IO)?;
    lock.try_lock()
        .map_err(|_| "Another add-on change is in progress")?;
    let path = root.join("registry.json");
    let mut registry = read(&path)?;
    let mut grants = BTreeSet::new();
    if let Some(old) = registry.get(&package.id) {
        if old.source != "community" {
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
            version: package.version.clone(),
            enabled: false,
            source: "community".into(),
            grants,
        },
    );
    let mut temp = tempfile::NamedTempFile::new_in(&root).map_err(|_| IO)?;
    serde_json::to_writer(&mut temp, &registry).map_err(|_| IO)?;
    temp.as_file().sync_all().map_err(|_| IO)?;
    fs::rename(staged.path(), &target).map_err(|_| IO)?;
    if temp.persist(path).is_err() {
        fs::rename(target, staged.path())
            .map_err(|_| "Registry unchanged. A staged version needs cleanup.")?;
        return Err(IO);
    }
    Ok(package)
}
