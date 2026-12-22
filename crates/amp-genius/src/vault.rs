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
    use std::{os::windows::process::CommandExt, process::Command};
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
    let status = Command::new(bin.join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .creation_flags(0x08000000)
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
#[cfg(not(target_os = "android"))]
fn entry() -> Result<keyring::Entry> {
    keyring::Entry::new(
        amp_engine_sdk::secrets::SERVICE,
        amp_engine_sdk::secrets::ACOUSTID,
    )
    .map_err(|_| failed())
}
fn read_server(dir: &Path) -> Option<String> {
    let folder = secrets(dir).ok()?;
    let path = folder.join("acoustid.key");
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
    if role == Role::Phone {
        return None;
    }
    if let Ok(v) = std::env::var("AMP_ACOUSTID_KEY")
        && !v.trim().is_empty()
    {
        return Some(v);
    }
    if role == Role::Server {
        return read_server(dir);
    }
    #[cfg(not(target_os = "android"))]
    return entry().ok()?.get_password().ok();
    #[cfg(target_os = "android")]
    None
}
fn store(dir: &Path, role: Role, key: &str) -> Result<()> {
    if role == Role::Server {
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
        tmp.persist(folder.join("acoustid.key"))
            .map_err(|_| failed())?;
        return Ok(());
    }
    #[cfg(not(target_os = "android"))]
    if role == Role::Desktop {
        return entry()?.set_password(key).map_err(|_| failed());
    }
    Err(denied())
}
pub fn status(ctx: &Ctx, role: Role) -> Value {
    let s = ctx.settings().get();
    json!(wire::SetupStatus {
        first_run: s["configured"] != true,
        online: s["online"] == true,
        key: if read(&ctx.data_dir(), role).is_some() {
            "set".into()
        } else {
            "not set".into()
        },
        write_tags: s["write_tags"] == true,
        organize: s["organize"] == true,
        registration_url: "https://acoustid.org/new-application".into()
    })
}
pub async fn configure(ctx: &Ctx, role: Role, p: Value) -> Result<Value> {
    let config: wire::Setup = parse(p)?;
    if role == Role::Phone {
        return Err(denied());
    }
    let mut s = ctx.settings().get();
    if let Some(key) = config.key.filter(|k| !k.trim().is_empty()) {
        if !config.online || key.len() > 512 || key.chars().any(char::is_whitespace) {
            return Err(bad());
        }
        let check = ask(ctx, "quick", "validate_key", json!({"key":key})).await?;
        if check["valid"] != true {
            let msg = check["message"]
                .as_str()
                .filter(|s| !s.contains(&key) && s.len() < 240)
                .unwrap_or("The application key was rejected.");
            return Err(ApiError::new(ErrorCode::BadParams, msg));
        }
        store(&ctx.data_dir(), role, &key)?;
    }
    s["configured"] = json!(true);
    s["online"] = json!(config.online);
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
        assert!(read_server(&dir).is_none());
    }
}
