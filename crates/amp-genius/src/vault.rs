use super::*;
use std::io::Write;
use std::path::Path;

fn secrets(dir: &Path) -> Result<PathBuf> {
    Ok(dir
        .parent()
        .and_then(Path::parent)
        .ok_or_else(failed)?
        .join("secrets"))
}
#[cfg(windows)]
fn restrict(dir: &Path) -> Result<()> {
    let bin = PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(failed)?).join("System32");
    // /grant:r alone preserves explicit ACEs for other principals. Replace the DACL,
    // then re-read it before writing even a temporary credential.
    let script = r#"
$ErrorActionPreference = 'Stop'
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
$folder = [System.IO.DirectoryInfo]::new($env:AMP_KEY_DIRECTORY)
$acl = [System.Security.AccessControl.DirectorySecurity]::new()
$acl.SetAccessRuleProtection($true, $false)
$acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
    $sid, 'FullControl', 'ObjectInherit, ContainerInherit', 'None', 'Allow'))
$folder.SetAccessControl($acl)
$actual = $folder.GetAccessControl()
$rules = $actual.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])
if (!$actual.AreAccessRulesProtected -or $rules.Count -ne 1 -or
    $rules[0].IdentityReference -ne $sid -or $rules[0].AccessControlType -ne 'Allow' -or
    [int]$rules[0].InheritanceFlags -ne 3 -or [int]$rules[0].PropagationFlags -ne 0 -or
    $rules[0].FileSystemRights -ne 'FullControl') { exit 1 }
"#;
    let status = amp_process::command(bin.join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .env_remove("AMP_ACOUSTID_KEY")
        .env("AMP_KEY_DIRECTORY", dir)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .map_err(|_| failed())?;
    if !status.status.success() {
        return Err(ApiError::new(
            ErrorCode::Failed,
            "This profile cannot enforce owner-only permissions. Use a protected profile or AMP_ACOUSTID_KEY.",
        ));
    }
    Ok(())
}
#[cfg(unix)]
fn restrict(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|_| failed())
}
#[cfg(not(any(target_os = "android", test)))]
fn entry(dir: &Path, shared: bool) -> Result<keyring::Entry> {
    use sha2::{Digest, Sha256};
    let account = if shared {
        format!(
            "shared-acoustid-{:x}",
            Sha256::digest(dir.as_os_str().as_encoded_bytes())
        )
    } else {
        "acoustid".to_owned()
    };
    keyring::Entry::new("cloud.gitwide.ampverse.v2", &account).map_err(|_| failed())
}
fn filename(shared: bool) -> &'static str {
    if shared {
        "acoustid.shared"
    } else {
        "acoustid.key"
    }
}
fn read_server(dir: &Path, shared: bool) -> Option<String> {
    let folder = secrets(dir).ok()?;
    let path = folder.join(filename(shared));
    let parent = fs::symlink_metadata(&folder).ok()?;
    let file = fs::symlink_metadata(&path).ok()?;
    if !parent.is_dir() || !file.is_file() || !(1..=512).contains(&file.len()) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (parent.permissions().mode() | file.permissions().mode()) & 0o077 != 0 {
            return None;
        }
    }
    fs::read_to_string(path)
        .ok()
        .filter(|s| !s.chars().any(char::is_whitespace))
}
pub fn read(dir: &Path, role: Role) -> Option<String> {
    slot(dir, role, false).or_else(|| slot(dir, role, true))
}
pub(super) fn slot(dir: &Path, role: Role, shared: bool) -> Option<String> {
    if role == Role::Phone {
        return None;
    }
    if !shared
        && !cfg!(test)
        && let Ok(v) = std::env::var("AMP_ACOUSTID_KEY")
        && !v.trim().is_empty()
    {
        return Some(v);
    }
    if role == Role::Server || cfg!(test) {
        return read_server(dir, shared);
    }
    #[cfg(not(any(target_os = "android", test)))]
    return entry(dir, shared).ok()?.get_password().ok();
    #[cfg(any(target_os = "android", test))]
    None
}
pub(super) fn store(dir: &Path, role: Role, key: &str, shared: bool) -> Result<()> {
    if role == Role::Phone {
        return Err(denied());
    }
    if role == Role::Server || cfg!(test) {
        let folder = secrets(dir)?;
        fs::create_dir_all(&folder).map_err(|_| failed())?;
        if !fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
            return Err(failed());
        }
        restrict(&folder)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&folder).map_err(|_| failed())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|_| failed())?;
        }
        tmp.write_all(key.as_bytes()).map_err(|_| failed())?;
        tmp.as_file().sync_all().map_err(|_| failed())?;
        tmp.persist(folder.join(filename(shared)))
            .map_err(|_| failed())?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "android", test)))]
    if role == Role::Desktop {
        return entry(dir, shared)?.set_password(key).map_err(|_| failed());
    }
    Err(denied())
}
pub(super) fn remove(dir: &Path, role: Role, shared: bool) -> Result<()> {
    if role == Role::Phone {
        return Err(denied());
    }
    if role == Role::Server || cfg!(test) {
        let folder = secrets(dir)?;
        if !folder.try_exists().map_err(|_| failed())? {
            return Ok(());
        }
        if !folder
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_dir())
        {
            return Err(failed());
        }
        return match fs::remove_file(folder.join(filename(shared))) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(failed()),
        };
    }
    #[cfg(not(any(target_os = "android", test)))]
    return match entry(dir, shared)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        _ => Err(failed()),
    };
    #[cfg(any(target_os = "android", test))]
    Err(denied())
}
pub fn status(ctx: &Ctx, role: Role) -> Value {
    let s = ctx.settings().get();
    let own = slot(&ctx.data_dir(), role, false).is_some();
    let shared = !own && slot(&ctx.data_dir(), role, true).is_some();
    let source = if own {
        Some("own".to_string())
    } else if shared {
        Some("shared".to_string())
    } else {
        None
    };
    let giving = role == Role::Desktop
        && own
        && s["paired"] == true
        && s["share_keys"] != false
        && s["server_has_key"] == false;
    let reason = if giving && s["key_admin"] != true {
        Some("admin".into())
    } else if giving && s["key_grant"] != true {
        Some("permission".into())
    } else {
        None
    };
    json!(wire::SetupStatus {
        key_source: source,
        key_from: if shared {
            s["key_from"].as_str().map(str::to_owned)
        } else {
            None
        },
        share_keys: s["share_keys"] != false,
        can_share_to_server: giving && reason.is_none(),
        server_has_key: s["server_has_key"].as_bool(),
        reason,
        first_run: s["configured"] != true,
        online: s["online"] == true,
        key: if own || shared {
            "set".into()
        } else {
            "not set".into()
        },
        write_tags: s["write_tags"] == true,
        organize: s["organize"] == true,
        registration_url: "https://acoustid.org/new-application".into()
    })
}
pub(super) async fn validate(ctx: &Ctx, key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 256 || key.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(bad());
    }
    let check = ask(ctx, "quick", "validate_key", json!({"key":key}))
        .await
        .map_err(|_| failed())?;
    if check["valid"] != true {
        return Err(ApiError::new(
            ErrorCode::BadParams,
            "The application key was rejected.",
        ));
    }
    Ok(())
}
pub async fn configure(ctx: &Ctx, role: Role, p: Value) -> Result<Value> {
    let config: wire::Setup = parse(p)?;
    if role == Role::Phone {
        return Err(denied());
    }
    let mut s = ctx.settings().get();
    if let Some(key) = config.key.filter(|k| !k.trim().is_empty()) {
        if config.online != Some(true) || config.clear_key == Some(true) {
            return Err(bad());
        }
        validate(ctx, &key).await?;
        store(&ctx.data_dir(), role, &key, false)?;
        remove(&ctx.data_dir(), role, true)?;
        s["key_from"] = Value::Null;
    } else if config.clear_key == Some(true) {
        remove(&ctx.data_dir(), role, true)?;
        remove(&ctx.data_dir(), role, false)?;
        s["key_from"] = Value::Null;
    }
    if let Some(share) = config.share_keys {
        if !share {
            remove(&ctx.data_dir(), role, true)?;
            s["key_from"] = Value::Null;
        }
        s["share_keys"] = json!(share);
    }
    if let Some(online) = config.online {
        s["configured"] = json!(true);
        s["online"] = json!(online);
    }
    s["key_updated"] = json!(
        sharing::timestamp().max(
            s["key_updated"]
                .as_u64()
                .unwrap_or_default()
                .saturating_add(1)
        )
    );
    if let Some(b) = config.write_tags {
        s["write_tags"] = json!(b)
    }
    if let Some(b) = config.organize {
        s["organize"] = json!(b)
    }
    ctx.settings().set(s)?;
    Ok(status(ctx, role))
}

#[test]
fn reject_malformed_key_files() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("engines/genius");
    let folder = secrets(&dir).unwrap();
    fs::create_dir(&folder).unwrap();
    let file = folder.join("acoustid.key");
    for invalid in [String::new(), " ".into(), "x".repeat(513)] {
        fs::write(&file, invalid).unwrap();
        assert!(read_server(&dir, false).is_none());
    }
}
