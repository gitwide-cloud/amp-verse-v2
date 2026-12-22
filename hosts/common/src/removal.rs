use super::*;
use axum::{
    Router,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use std::io::Write;
use tokio::sync::watch;

pub fn shutdown(host: Host) -> io::Result<(Router, watch::Receiver<bool>)> {
    let dir = profile_dir(host)?;
    let token = uuid::Uuid::new_v4().simple().to_string();
    let mut f = tempfile::NamedTempFile::new_in(&dir)?;
    f.write_all(token.as_bytes())?;
    f.persist(dir.join("uninstall-session"))?;
    let auth = format!("Bearer {token}");
    let (tx, rx) = watch::channel(false);
    let router = Router::new().route(
        "/_amp/shutdown",
        post(move |headers: HeaderMap| async move {
            if headers.contains_key("origin")
                || headers.get("authorization").and_then(|h| h.to_str().ok()) != Some(auth.as_str())
            {
                return StatusCode::FORBIDDEN;
            }
            let _ = tx.send(true);
            StatusCode::NO_CONTENT
        }),
    );
    Ok((router, rx))
}

pub fn launch(host: Host, preview: bool, remove: bool) -> io::Result<serde_json::Value> {
    let path = std::env::current_exe()?
        .with_file_name("amp-uninstall")
        .with_extension(std::env::consts::EXE_EXTENSION);
    if path.symlink_metadata()?.file_type().is_symlink()
        || std::env::var_os("AMP_TEST_PROFILE").is_some()
    {
        return Err(io::Error::other("Unavailable in a test profile"));
    }
    let mut cmd = std::process::Command::new(path);
    cmd.arg(match host {
        Host::Server => "--server",
        Host::Desktop => "--desktop",
    })
    .arg(if remove {
        "--remove-data"
    } else {
        "--keep-data"
    });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    if preview {
        let out = cmd.args(["--dry-run", "--json"]).output()?;
        return Ok(serde_json::from_slice(&out.stdout)?);
    }
    cmd.arg("--quiet").spawn()?;
    Ok(serde_json::json!({"started":true}))
}
