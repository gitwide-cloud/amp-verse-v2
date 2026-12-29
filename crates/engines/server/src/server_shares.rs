//! Read-only server shares. ACLs are checked again on every page and every block.
//! Never trust paths, profile IDs or admin flags asserted by a client.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Component,
};

const PAGE: usize = 50;
const BLOCK: usize = 24_576;

#[derive(Clone, Copy)]
pub(super) enum Access {
    Paired,
    TrustedVpn(bool),
    Locked,
    Unlocked,
    Host,
}

#[derive(Serialize, Deserialize)]
struct Share {
    id: String,
    name: String,
    path: String,
    profiles: Vec<String>,
}

pub(super) async fn request(
    ctx: &Ctx,
    access: Access,
    actor: &Value,
    profiles: &[Value],
    input: &Value,
) -> Result<Value> {
    let admin_profile = actor["admin"] == true && actor["child"] == false;
    let access = match access {
        Access::TrustedVpn(_) if actor["super_admin"] != true => Access::Paired,
        Access::TrustedVpn(true) => Access::Unlocked,
        Access::TrustedVpn(false) => Access::Locked,
        other => other,
    };
    let admin = admin_profile && matches!(access, Access::Host | Access::Unlocked);
    let id = actor["id"].as_str().ok_or_else(denied)?;
    let cfg = ctx.settings().get();
    let mut shares: Vec<Share> = match cfg.get("server_shares") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| failed())?,
        None => Vec::new(),
    };
    let share_id = input["id"].as_str();
    let action = input["action"].as_str().ok_or_else(bad)?;
    let dir = ctx.data_dir();
    let private = dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(&dir)
        .to_owned();
    let p = input.clone();
    match action {
        "list" | "permissions" => {
            let allowed: Vec<_> = shares
                .iter()
                .filter(|s| s.profiles.iter().any(|v| v == id))
                .map(|s| json!({"id":s.id,"name":s.name}))
                .collect();
            return Ok(
                json!({"shares":allowed,"server":discovery::name(ctx),"admin":admin,
                "shareUnlock":true,"canUnlock":admin_profile && matches!(access,Access::Locked)}),
            );
        }
        "open" | "read" => {
            let share = shares
                .into_iter()
                .find(|s| Some(s.id.as_str()) == share_id && s.profiles.iter().any(|v| v == id))
                .ok_or_else(denied)?;
            return tokio::task::spawn_blocking(move || access_share(&share, &p, &private))
                .await
                .map_err(|_| failed())?;
        }
        _ if !admin => return Err(denied()),
        "manage" => return Ok(json!({"shares":shares})),
        "remove" => {
            let n = shares
                .iter()
                .position(|s| Some(s.id.as_str()) == share_id)
                .ok_or_else(bad)?;
            shares.remove(n);
        }
        "browse" | "save" => {
            let path = input["path"].as_str().unwrap_or_default().to_owned();
            if path.len() > 2048 {
                return Err(bad());
            }
            let mut roots = Vec::new();
            #[cfg(windows)]
            if path.is_empty() || path.starts_with(r"\\") {
                // Never initiate SMB to an arbitrary hostname supplied by a paired device.
                let mut known: Vec<String> = shares.iter().map(|s| s.path.clone()).collect();
                if let Outcome::Ok(folders) = ctx.ask("library", "folders", json!({})).await {
                    known.extend(
                        folders
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v.as_str().map(str::to_owned)),
                    );
                }
                for value in known {
                    if let Some(root) = unc_root(&value)
                        && !roots.contains(&root)
                    {
                        roots.push(root)
                    }
                }
                if !matches!(access, Access::Host)
                    && !path.is_empty()
                    && !unc_root(&path)
                        .is_some_and(|r| roots.iter().any(|x| x.eq_ignore_ascii_case(&r)))
                {
                    return Err(denied());
                }
            }
            if action == "browse" {
                return tokio::task::spawn_blocking(move || browse(path, &p, &private, &mut roots))
                    .await
                    .map_err(|_| failed())?;
            }
            let name = input["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| {
                    !s.is_empty() && s.chars().count() <= 80 && !s.chars().any(char::is_control)
                })
                .ok_or_else(bad)?;
            let allowed: Vec<String> =
                serde_json::from_value(input["profiles"].clone()).map_err(|_| bad())?;
            if allowed.len() > profiles.len()
                || allowed
                    .iter()
                    .any(|k| !profiles.iter().any(|r| r["id"] == k.as_str()))
            {
                return Err(bad());
            }
            let path = tokio::task::spawn_blocking(move || {
                let root = absolute(&path)?;
                if root.parent().is_none() {
                    return Err(bad());
                }
                let resolved = check(&root, &private, true)?;
                fs::read_dir(&resolved).map_err(|_| denied())?;
                Ok(path)
            })
            .await
            .map_err(|_| failed())??;
            let key = if let Some(key) = share_id {
                let n = shares.iter().position(|s| s.id == key).ok_or_else(bad)?;
                shares.remove(n);
                key.to_owned()
            } else {
                if shares.len() >= 128 {
                    return Err(bad());
                }
                format!("{:032x}", rand::random::<u128>())
            };
            shares.push(Share {
                id: key,
                name: name.into(),
                profiles: allowed,
                path,
            });
        }
        _ => return Err(bad()),
    }
    let mut cfg = ctx.settings().get();
    cfg["server_shares"] = json!(shares);
    ctx.settings().set(cfg)?;
    Ok(if action == "save" {
        json!({"id":shares.last().ok_or_else(failed)?.id})
    } else {
        json!({})
    })
}

#[cfg(windows)]
fn unc_root(s: &str) -> Option<String> {
    let mut parts = s.strip_prefix(r"\\")?.split('\\');
    let (server, share) = (parts.next()?, parts.next()?);
    (safe(server) && safe(share) && !share.ends_with('$')).then(|| format!(r"\\{server}\{share}\"))
}

fn safe(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && !s.ends_with(['.', ' '])
        && !s.contains(['\\', '/', ':', '?', '*', '<', '>', '|', '"'])
        && !s.chars().any(char::is_control)
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "windows"
                | "programdata"
                | "appdata"
                | "system volume information"
                | "$recycle.bin"
                | "etc"
                | "proc"
                | "dev"
                | "sys"
                | "root"
                | "boot"
                | "run"
                | "private"
        )
        && !matches!(
            s.split('.')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase()
                .as_str(),
            "CON"
                | "AUX"
                | "NUL"
                | "PRN"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

fn absolute(path: &str) -> Result<PathBuf> {
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(bad());
    }
    #[cfg(windows)]
    if path.contains('/') || (path.starts_with(r"\\") && unc_root(path).is_none()) {
        return Err(bad());
    }
    Ok(p.to_owned())
}

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

// Check each component (including junctions) before descent. No caller-selected
// absolute paths ever reach the data plane.
fn check(path: &Path, private: &Path, sharing: bool) -> Result<PathBuf> {
    let mut prefix = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => {
                prefix.push(c);
                continue;
            }
            Component::Normal(name) if name.to_str().is_some_and(safe) => prefix.push(name),
            _ => return Err(denied()),
        }
        if link(&prefix.symlink_metadata().map_err(|_| denied())?) {
            return Err(denied());
        }
    }
    let resolved = path.canonicalize().map_err(|_| denied())?;
    let private = private.canonicalize().map_err(|_| denied())?;
    if resolved.starts_with(&private) || (sharing && private.starts_with(&resolved)) {
        return Err(denied());
    }
    Ok(resolved)
}

fn browse(path: String, p: &Value, private: &Path, roots: &mut Vec<String>) -> Result<Value> {
    if path.is_empty() {
        #[cfg(windows)]
        {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn GetLogicalDrives() -> u32;
            }
            // SAFETY: no pointer arguments, returns the process-visible drive bitmap.
            let drives = unsafe { GetLogicalDrives() };
            for i in 0..26u8 {
                if drives & (1 << i) != 0 {
                    roots.push(format!("{}:\\", (b'A' + i) as char))
                }
            }
        }
        #[cfg(not(windows))]
        roots.push("/".to_owned());
        let entries: Vec<_> = roots.iter().map(|r| json!({"name":r,"path":r})).collect();
        return Ok(json!({"path":"","parent":"","entries":entries,"more":false}));
    }
    let dir = absolute(&path)?;
    check(&dir, private, false)?;
    let mut page = entries(&dir, p, true)?;
    page["path"] = json!(path);
    page["parent"] = json!(dir.parent().unwrap_or(Path::new("")));
    Ok(page)
}

fn version(meta: &fs::Metadata) -> Result<String> {
    let stamp = meta
        .modified()
        .map_err(|_| failed())?
        .duration_since(UNIX_EPOCH)
        .map_err(|_| failed())?;
    Ok(format!("{}-{}", meta.len(), stamp.as_nanos()))
}

fn entries(dir: &Path, p: &Value, browse: bool) -> Result<Value> {
    let offset = p["offset"].as_u64().unwrap_or(0).min(1_000_000) as usize;
    let mut items = Vec::new();
    let mut skip = offset;
    for ent in fs::read_dir(dir).map_err(|_| denied())?.flatten() {
        let Ok(name) = ent.file_name().into_string() else {
            continue;
        };
        if !safe(&name) {
            continue;
        }
        let Ok(meta) = ent.metadata() else { continue };
        if link(&meta) || !(meta.is_dir() || (!browse && meta.is_file())) {
            continue;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if items.len() == PAGE {
            return Ok(json!({"entries":items,"more":true}));
        }
        items.push(if browse{json!({"name":name,"path":ent.path()})}else{
            json!({"name":name,"dir":meta.is_dir(),"size":meta.len(),"version":if meta.is_dir(){String::new()}else{version(&meta)?}})
        })
    }
    Ok(json!({"entries":items,"more":false}))
}

fn access_share(share: &Share, p: &Value, private: &Path) -> Result<Value> {
    let root = absolute(&share.path)?;
    let base = check(&root, private, true)?;
    read_under(&base, p)
}

fn read_under(base: &Path, p: &Value) -> Result<Value> {
    let relative = p["path"].as_str().unwrap_or_default();
    let mut file = base.to_owned();
    if relative.len() > 2048 {
        return Err(bad());
    }
    if !relative.is_empty() {
        for name in relative.split('/') {
            if !safe(name) {
                return Err(denied());
            }
            file.push(name);
            let meta = file.symlink_metadata().map_err(|_| denied())?;
            if link(&meta) || (!meta.is_file() && !meta.is_dir()) {
                return Err(denied());
            }
        }
    }
    if !file.canonicalize().map_err(|_| denied())?.starts_with(base) {
        return Err(denied());
    }
    if p["action"] == "open" {
        return entries(&file, p, false);
    }
    if !file.is_file() {
        return Err(denied());
    }
    let mut reader = fs::File::open(&file).map_err(|_| denied())?;
    let meta = reader.metadata().map_err(|_| failed())?;
    if !meta.is_file() || link(&meta) || p["version"] != version(&meta)? {
        return Err(denied());
    }
    verify_handle(&reader, base)?;
    let at = p["at"]
        .as_u64()
        .filter(|&n| n <= meta.len())
        .ok_or_else(bad)?;
    reader.seek(SeekFrom::Start(at)).map_err(|_| failed())?;
    let mut buf = vec![0; (meta.len() - at).min(BLOCK as u64) as usize];
    reader.read_exact(&mut buf).map_err(|_| failed())?;
    Ok(json!({"data":STANDARD.encode(buf)}))
}

// Check the actual file handle, even if a local writer swapped a path after validation.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn verify_handle(f: &fs::File, base: &Path) -> Result<()> {
    use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
    let actual = fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd())).map_err(|_| denied())?;
    if !actual.starts_with(base) || f.metadata().map_err(|_| denied())?.nlink() != 1 {
        return Err(denied());
    }
    Ok(())
}
#[cfg(windows)]
fn verify_handle(f: &fs::File, base: &Path) -> Result<()> {
    use std::os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, RawHandle},
    };
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(h: RawHandle, path: *mut u16, len: u32, flags: u32) -> u32;
        fn GetFileInformationByHandle(h: RawHandle, info: *mut u32) -> i32;
    }
    let mut path = vec![0u16; 32768];
    // BY_HANDLE_FILE_INFORMATION has 13 DWORD fields including its three FILETIMEs.
    let mut info = [0u32; 13];
    // SAFETY: f owns the handle, path has the specified capacity and info has 52 writable bytes.
    let (n, ok) = unsafe {
        (
            GetFinalPathNameByHandleW(f.as_raw_handle(), path.as_mut_ptr(), path.len() as u32, 0)
                as usize,
            GetFileInformationByHandle(f.as_raw_handle(), info.as_mut_ptr()),
        )
    };
    if n == 0 || n >= path.len() || ok == 0 || info[10] != 1 || info[0] & 0x400 != 0 {
        return Err(denied());
    }
    let actual = PathBuf::from(std::ffi::OsString::from_wide(&path[..n]));
    if !actual.starts_with(base) {
        return Err(denied());
    }
    Ok(())
}
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
fn verify_handle(_: &fs::File, _: &Path) -> Result<()> {
    Err(denied())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocks_are_bounded_and_cannot_escape() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let data = vec![42u8; BLOCK + 1];
        fs::write(base.join("test.mp4"), &data).unwrap();
        let page = read_under(&base, &json!({"action":"open"})).unwrap();
        let mut p = json!({"action":"read","path":"test.mp4","at":0,"version":page["entries"][0]["version"]});
        assert_eq!(
            read_under(&base, &p).unwrap()["data"],
            STANDARD.encode(&data[..BLOCK])
        );
        p["at"] = json!(BLOCK);
        assert_eq!(
            read_under(&base, &p).unwrap()["data"],
            STANDARD.encode([42])
        );
        p["version"] = json!("expired");
        assert!(read_under(&base, &p).is_err());
        for path in [
            "../secret",
            "/etc",
            r"C:\Windows",
            "nested/../x",
            "test.mp4:ads",
            r"\\server\share",
            "NUL",
        ] {
            assert!(read_under(&base, &json!({"action":"open","path":path})).is_err());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.parent().unwrap(), base.join("escape")).unwrap();
            assert!(read_under(&base, &json!({"action":"open","path":"escape"})).is_err());
        }
    }

    #[tokio::test]
    async fn listing_and_revoke_use_server_acl() {
        let tmp = tempfile::tempdir().unwrap();
        let core = std::sync::Arc::new(FakeCore::default());
        let ctx = core.ctx("server".parse().unwrap(), tmp.path().into());
        ctx.settings().set(json!({"server_shares":[{"id":"s","path":"private","name":"Movies","profiles":["kid"]}]})).unwrap();
        let kid = json!({"id":"kid","child":true,"admin":true});
        let dad = json!({"id":"dad","child":false,"admin":true});
        let list = json!({"action":"list"});
        let owner = json!({"id":"dad","admin":true,"super_admin":true,"child":false});
        let manage = json!({"action":"manage"});
        for (access, actor, allowed) in [
            (Access::TrustedVpn(false), &owner, false),
            (Access::TrustedVpn(true), &owner, true),
            (Access::TrustedVpn(true), &dad, false),
            (Access::Paired, &owner, false),
            (Access::Unlocked, &owner, true),
        ] {
            assert_eq!(
                request(&ctx, access, actor, &[], &manage).await.is_ok(),
                allowed
            );
        }
        assert_eq!(
            request(&ctx, Access::TrustedVpn(false), &owner, &[], &list)
                .await
                .unwrap()["canUnlock"],
            true
        );
        let remove = json!({"action":"remove","id":"s"});
        let view = request(&ctx, Access::Paired, &kid, &[], &list)
            .await
            .unwrap();
        assert_eq!(view["shares"], json!([{"id":"s","name":"Movies"}]));
        assert_eq!(
            request(&ctx, Access::Host, &dad, &[], &list).await.unwrap()["shares"],
            json!([])
        );
        assert!(
            request(&ctx, Access::Host, &kid, &[], &remove)
                .await
                .is_err()
        );
        assert!(
            request(&ctx, Access::Locked, &dad, &[], &remove)
                .await
                .is_err()
        );
        request(&ctx, Access::Unlocked, &dad, &[], &remove)
            .await
            .unwrap();
        assert_eq!(
            request(&ctx, Access::Paired, &kid, &[], &list)
                .await
                .unwrap()["shares"],
            json!([])
        );
    }
}
