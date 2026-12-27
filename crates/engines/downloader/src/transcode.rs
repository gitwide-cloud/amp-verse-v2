use crate::engine::Format;
use crate::provider::{Error, Result};
use std::path::Path;
mod local;
#[cfg(not(target_os = "android"))]
use std::process::Stdio;
#[cfg(not(target_os = "android"))]
use tokio::process::Command;

pub async fn convert(
    program: &Path,
    src: &Path,
    dst: &Path,
    bitrate: &str,
    format: Format,
) -> Result<()> {
    #[cfg(not(target_os = "android"))]
    if !program.as_os_str().is_empty() && matches!(format, Format::Mp3 | Format::M4a) {
        return external(program, src, dst, bitrate, matches!(format, Format::Mp3)).await;
    }
    #[cfg(target_os = "android")]
    let _ = program;
    local::convert(src, dst, bitrate, format).await
}

#[cfg(not(target_os = "android"))]
async fn external(program: &Path, src: &Path, dst: &Path, bitrate: &str, mp3: bool) -> Result<()> {
    let mut command = Command::from(amp_process::command(program));
    command
        .args([
            "-hide_banner",
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(src)
        .args([
            "-map",
            "0:a:0",
            "-vn",
            "-codec:a",
            if mp3 { "libmp3lame" } else { "aac" },
            "-ar",
            "44100",
            "-b:a",
            bitrate,
            "-f",
            if mp3 { "mp3" } else { "ipod" },
        ])
        .arg(dst)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|e| Error::Msg(format!("cannot run converter: {e}")))?;
    let status =
        match tokio::time::timeout(std::time::Duration::from_secs(1800), child.wait()).await {
            Ok(status) => status?,
            Err(_) => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(Error::Msg("conversion timed out".into()));
            }
        };
    if !status.success() || std::fs::metadata(dst)?.len() == 0 {
        return Err(Error::Msg(format!("conversion failed ({status})")));
    }
    Ok(())
}
