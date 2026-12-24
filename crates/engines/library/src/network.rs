use super::*;
use std::io;

fn share(path: &str) -> Option<(&str, &str)> {
    let mut parts = path
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| path.strip_prefix(r"\\"))?
        .split('\\');
    let server = parts.next()?;
    let name = parts.next()?;
    if [server, name].iter().any(|s| {
        s.is_empty()
            || matches!(*s, "." | ".." | "?")
            || s.contains(['/', ':', '@'])
            || s.chars().any(char::is_control)
    }) {
        return None;
    }
    Some((server, name))
}
pub fn network(path: &str) -> bool {
    share(path).is_some()
}
fn drive(path: &str) -> bool {
    matches!(
        path.as_bytes(),
        [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\' | b'/', ..]
    )
}
fn resolve(path: String, lookup: impl FnOnce(&str) -> Option<String>) -> String {
    if drive(&path)
        && let Some(mapped) = lookup(&path).filter(|v| network(v))
    {
        return mapped;
    }
    path
}
pub fn mapped(path: String) -> String {
    resolve(path, universal)
}
#[cfg(not(windows))]
fn universal(_: &str) -> Option<String> {
    None
}
#[cfg(windows)]
fn universal(path: &str) -> Option<String> {
    use windows_sys::Win32::NetworkManagement::WNet::{
        UNIVERSAL_NAME_INFO_LEVEL, UNIVERSAL_NAME_INFOW, WNetGetUniversalNameW,
    };
    if path.contains('\0') {
        return None;
    }
    let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
    let mut buffer = vec![0usize; 8194];
    let mut bytes = std::mem::size_of_val(buffer.as_slice()) as u32;
    // The aligned buffer owns both the returned header and the UTF-16 name.
    let ptr = unsafe {
        if WNetGetUniversalNameW(
            wide.as_ptr(),
            UNIVERSAL_NAME_INFO_LEVEL,
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        ) != 0
        {
            return None;
        }
        (*buffer.as_ptr().cast::<UNIVERSAL_NAME_INFOW>()).lpUniversalName
    };
    let offset = (ptr as usize).checked_sub(buffer.as_ptr() as usize)?;
    let len = std::mem::size_of_val(buffer.as_slice()).checked_sub(offset)? / 2;
    if !offset.is_multiple_of(2) {
        return None;
    }
    let units =
        unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u16>().add(offset / 2), len) };
    String::from_utf16(&units[..units.iter().position(|&c| c == 0)?]).ok()
}
pub fn error(path: &str, e: io::Error, other: impl FnOnce(io::Error) -> ApiError) -> ApiError {
    if let Some((server, name)) = share(path) {
        if e.kind() == io::ErrorKind::PermissionDenied
            || matches!(e.raw_os_error(), Some(86 | 1326 | 1219))
        {
            return ApiError::new(
                ErrorCode::Denied,
                format!(r"Sign in to \\{server}\{name} to use it."),
            );
        }
        return ApiError::new(
            ErrorCode::NotFound,
            format!("Can't reach {server}. Is it on and on this network?"),
        );
    }
    if cfg!(windows)
        && drive(path)
        && e.kind() == io::ErrorKind::NotFound
        && !Path::new(&path[..3]).exists()
    {
        return ApiError::new(
            ErrorCode::NotFound,
            format!(
                r"{} is a mapped drive the server can't see. Add it as \\NAS\Music instead.",
                &path[..2]
            ),
        );
    }
    other(e)
}

pub fn scan_error(path: &str, e: io::Error) -> ApiError {
    if let Some((server, name)) = share(path) {
        if e.kind() == io::ErrorKind::PermissionDenied
            || matches!(e.raw_os_error(), Some(86 | 1326 | 1219))
        {
            return ApiError::new(
                ErrorCode::Denied,
                format!(r"The server isn't allowed into \\{server}\{name}. Sign in to the share."),
            );
        }
        if e.kind() == io::ErrorKind::NotFound
            && !matches!(e.raw_os_error(), Some(53 | 67 | 1231))
            && !path.trim_end_matches('\\').ends_with(&format!(r"\{name}"))
        {
            return ApiError::new(
                ErrorCode::NotFound,
                "That folder doesn't exist on the server.",
            );
        }
    }
    let clean = path
        .strip_prefix(r"\\?\")
        .filter(|s| drive(s))
        .unwrap_or(path);
    error(clean, e, |e| match e.kind() {
        io::ErrorKind::PermissionDenied => ApiError::new(
            ErrorCode::Denied,
            "The server isn't allowed into that folder.",
        ),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => ApiError::new(
            ErrorCode::NotFound,
            "That folder doesn't exist on the server.",
        ),
        _ => ApiError::new(
            ErrorCode::Failed,
            "The server couldn't read that folder. Check the server log.",
        ),
    })
}

#[cfg(not(windows))]
pub fn connect(_: Value) -> Result<Value, ApiError> {
    Err(ApiError::new(
        ErrorCode::NotImplemented,
        "Mount the share on the server first (e.g. /mnt/nas).",
    ))
}
#[cfg(windows)]
pub fn connect(p: Value) -> Result<Value, ApiError> {
    let path = p["share"].as_str().ok_or_else(bad)?;
    let (server, name) = share(path).ok_or_else(bad)?;
    if path != format!(r"\\{server}\{name}") {
        return Err(bad());
    }
    let user = p["user"].as_str().ok_or_else(bad)?;
    let password = p["password"].as_str().ok_or_else(bad)?;
    if user.trim().is_empty()
        || password.is_empty()
        || user.contains('\0')
        || password.contains('\0')
    {
        return Err(bad());
    }
    attach(path, user, password)?;
    vault(path, user)?.set_password(password).map_err(|_| {
        ApiError::new(
            ErrorCode::Failed,
            "Windows could not remember the share sign-in.",
        )
    })?;
    Ok(json!({"connected":true}))
}
#[cfg(windows)]
fn vault(path: &str, user: &str) -> Result<keyring::Entry, ApiError> {
    keyring::Entry::new_with_target(&format!("AMPVerse:{path}"), "AMPVerse", user)
        .map_err(|_| failed())
}
#[cfg(windows)]
fn attach(path: &str, user: &str, password: &str) -> Result<(), ApiError> {
    use windows_sys::Win32::NetworkManagement::WNet::{
        NETRESOURCEW, RESOURCETYPE_DISK, WNetAddConnection2W,
    };
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut remote = wide(path);
    let user = wide(user);
    let mut secret = wide(password);
    let resource = NETRESOURCEW {
        dwType: RESOURCETYPE_DISK,
        lpRemoteName: remote.as_mut_ptr(),
        ..Default::default()
    };
    // All three UTF-16 buffers remain live for this synchronous connection attempt.
    let result = unsafe { WNetAddConnection2W(&resource, secret.as_ptr(), user.as_ptr(), 0) };
    secret.fill(0);
    if result != 0 {
        return Err(error(
            path,
            io::Error::from_raw_os_error(result as i32),
            |_| failed(),
        ));
    }
    Ok(())
}
#[cfg(windows)]
pub fn reconnect(path: &str) {
    let Some((server, name)) = share(path) else {
        return;
    };
    let root = format!(r"\\{server}\{name}");
    if let Ok(entry) = vault(&root, "AMPVerse")
        && let Ok(attrs) = entry.get_attributes()
        && let Some(user) = attrs.get("username")
        && let Ok(secret) = entry.get_password()
    {
        let _ = attach(&root, user, &secret);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_errors_keep_private_paths_out_of_messages() {
        let path = r"\\?\UNC\NAS\Music\private";
        let denied = scan_error(path, io::ErrorKind::PermissionDenied.into());
        assert_eq!(denied.code, ErrorCode::Denied);
        assert_eq!(
            denied.message,
            r"The server isn't allowed into \\NAS\Music. Sign in to the share."
        );
        let lost = scan_error(path, io::ErrorKind::TimedOut.into());
        assert_eq!(lost.code, ErrorCode::NotFound);
        assert_eq!(
            lost.message,
            "Can't reach NAS. Is it on and on this network?"
        );
    }
    #[test]
    fn maps_drive_and_only_reports_share() {
        let unc = resolve(r"V:\Private Folder".into(), |_| {
            Some(r"\\NAS\Music\Private Folder".into())
        });
        assert_eq!(unc, r"\\NAS\Music\Private Folder");
        let denied = error(&unc, io::ErrorKind::PermissionDenied.into(), |_| bad());
        assert_eq!(denied.code, ErrorCode::Denied);
        assert_eq!(denied.message, r"Sign in to \\NAS\Music to use it.");
        assert_eq!(
            error(&unc, io::ErrorKind::TimedOut.into(), |_| bad()).code,
            ErrorCode::NotFound
        );
    }
}
