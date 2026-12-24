//! The tray server is a separate per-user Windows installation. It never
//! replaces the desktop's built-in client engine or joins the process registry.
use super::{Entry, KEY, PublicKey, cached, load};
use amp_api::Request;
use amp_engine_sdk::Ctx;
use semver::Version;
use serde_json::{Value, json};
use std::{
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WOW64_32KEY},
};

const NOT_INSTALLED: &str = "Install AMP Verse Server first.";
const FAILED: &str = "Windows Server Setup did not finish. Check Setup and try again.";
const UNAVAILABLE: &str = "The verified Windows Server installer isn't available for this release.";

struct Installed {
    exe: PathBuf,
    version: Version,
    size: u64,
}

fn detect(root: &Path, location: &Path, version: &str) -> Option<Installed> {
    let expected = root.join("AMP Verse v2 Server").join("bin");
    if location != expected {
        return None;
    }
    let exe = expected.join("amp-server.exe");
    let file = fs::symlink_metadata(&exe).ok()?;
    if !file.is_file() {
        return None;
    }
    Some(Installed {
        exe,
        version: Version::parse(version).ok()?,
        size: file.len(),
    })
}

fn installed() -> Option<Installed> {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\AMPVerseV2Server",
            KEY_READ | KEY_WOW64_32KEY,
        )
        .ok()?;
    let location: String = key.get_value("InstallLocation").ok()?;
    let version: String = key.get_value("DisplayVersion").ok()?;
    detect(&root, Path::new(&location), &version)
}

fn newer(entry: &Entry, current: &Installed) -> bool {
    Version::parse(&entry.version).is_ok_and(|v| v.cmp_precedence(&current.version).is_gt())
}

pub(super) fn update_ready(entry: &Entry) -> bool {
    installed().is_some_and(|c| newer(entry, &c))
}

fn info(current: Option<&Installed>, entry: Option<&Entry>, inspect: bool) -> Value {
    let update = entry
        .filter(|e| current.is_some_and(|c| newer(e, c)))
        .map(|e| json!({"version":e.version,"notes":e.notes,"new_permissions":[]}));
    let (version, size) = match (inspect, current, entry) {
        (true, _, Some(e)) => (e.version.clone(), e.size),
        (_, Some(c), _) => (c.version.to_string(), c.size),
        _ => return Value::Null,
    };
    let permissions=[
        ("net.lan","Use your home network","Serve paired devices on your local network."),
        ("files","Read files and write server data","Read selected folders and store the server database."),
        ("library.read","Read your music library","Share the songs you select with paired clients."),
    ].map(|(name,label,why)|json!({"name":name,"label":label,"why":why,"granted":current.is_some(),"new":current.is_none()}));
    json!({"id":"server","name":"Server","icon_letter":"S","version":version,
        "description":"Install the separate AMP Verse tray server for this Windows account.",
        "publisher":{"name":"AMP Verse"},"official":true,"warnings":[],"enabled":current.is_some(),
        "state":if update.is_some(){"update_ready"}else{"stopped"},"permissions":permissions,
        "size_bytes":size,"runs_on":"local","uses":{},"needs":[],"skin_tokens":[],"skin_parts":[],
        "provides":["server"],"update":update,"trust":"Windows Setup installs a separate program with your account's access. AMP Verse verifies it against the signed catalog. Manage its permissions and startup in the Server launcher."})
}

pub(crate) fn with_installed(mut items: Vec<Value>, profile: &Path) -> Vec<Value> {
    if let Some(current) = installed() {
        let entry = PublicKey::decode(KEY)
            .ok()
            .and_then(|key| cached(&key, &profile.join("addon-index.cache")))
            .and_then(|entries| entries.into_iter().find(|e| e.id == "server"));
        items.push(info(Some(&current), entry.as_ref(), false));
    }
    items
}

fn setup(mut file: fs::File, size: u64, sha256: &str) -> Result<(), &'static str> {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().map_err(|_| FAILED)?;
    let path = dir.path().join("AMP-Verse-Server-Setup.exe");
    {
        let mut out = fs::File::create_new(&path).map_err(|_| FAILED)?;
        if io::copy(&mut file, &mut out).map_err(|_| FAILED)? != size {
            return Err(super::MISMATCH);
        }
    }
    // Deny writes and deletion through process creation. Recheck the exact
    // named file Windows will execute, not only the downloaded temporary file.
    let mut locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .map_err(|_| FAILED)?;
    let mut hash = Sha256::new();
    if io::copy(&mut locked, &mut hash).map_err(|_| FAILED)? != size
        || !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(sha256)
    {
        return Err(super::MISMATCH);
    }
    let status = Command::new(path)
        .current_dir(dir.path())
        .status()
        .map_err(|_| FAILED)?;
    if !status.success() {
        return Err(FAILED);
    }
    Ok(())
}

pub(crate) async fn handle(
    profile: &Path,
    req: &Request,
    ctx: &Ctx,
) -> Result<Value, &'static str> {
    let current = installed();
    match req.method.as_str() {
        "open_server" | "enable" => {
            let exe = current.ok_or(NOT_INSTALLED)?.exe;
            Command::new(&exe)
                .current_dir(exe.parent().ok_or(FAILED)?)
                .spawn()
                .map_err(|_| "Cannot open the Server launcher.")?;
            return Ok(Value::Null);
        }
        "grant"
            if current.is_some()
                && req.params["on"] == true
                && matches!(
                    req.params["permission"].as_str(),
                    Some("files" | "net.lan" | "library.read")
                ) =>
        {
            return Ok(Value::Null);
        }
        "install" if current.is_some() => {
            return Err("Server is already installed. Open it from Installed.");
        }
        "update" if current.is_none() => return Err(NOT_INSTALLED),
        "inspect" | "install" | "update" => {}
        _ => return Err("Manage the tray server in Server settings or Windows Installed apps."),
    }
    let catalog = load(profile).await;
    let entry = catalog
        .addons
        .iter()
        .find(|e| e.id == "server")
        .ok_or(UNAVAILABLE)?;
    if req.method == "inspect" {
        return Ok(info(current.as_ref(), Some(entry), true));
    }
    if let Some(c) = &current
        && (!newer(entry, c) || req.params["approve"]["version"] != entry.version)
    {
        return Err("Review the current Server update before installing.");
    }
    let file = catalog.download("server", "windows-x64", Some(ctx)).await?;
    let size = entry.size;
    let digest = entry.platforms["windows-x64"].sha256.clone();
    tokio::task::spawn_blocking(move || setup(file, size, &digest))
        .await
        .map_err(|_| FAILED)??;
    let after = installed().ok_or(FAILED)?;
    if after.version.to_string() != entry.version {
        return Err(FAILED);
    }
    ctx.announce("addons.changed", json!({"id":"server"}));
    Ok(info(Some(&after), None, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installation_requires_local_server_and_checks_for_updates() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("AMP Verse v2 Server/bin");
        fs::create_dir_all(&bin).unwrap();
        let version = "2.0.0-alpha.31";
        assert!(detect(dir.path(), &bin, version).is_none());
        fs::write(bin.join("amp-server.exe"), b"fixture").unwrap();
        assert!(detect(dir.path(), dir.path(), version).is_none());
        let current = detect(dir.path(), &bin, version).unwrap();
        let mut entry:Entry=serde_json::from_value(json!({"id":"server","name":"Server","version":"2.0.0-alpha.35","min_app":"2.0.0","size":42,"permissions":[],"provides":["server"],"platforms":{}})).unwrap();
        assert_eq!(info(None, Some(&entry), true)["enabled"], false);
        let card = info(Some(&current), Some(&entry), false);
        assert_eq!(card["version"], version);
        assert_eq!(card["update"]["version"], entry.version);
        assert_eq!(info(Some(&current), Some(&entry), true)["size_bytes"], 42);
        entry.version = version.into();
        assert!(info(Some(&current), Some(&entry), false)["update"].is_null());
    }
}
