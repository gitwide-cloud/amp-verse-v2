//! Session-only loudness for unprepared local music. No preparation writes.
use super::*;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::AsyncReadExt;

const OUTPUT_LIMIT: u64 = 65536;
#[derive(Clone, Debug)]
pub struct Decision {
    pub gain_db: f32,
    pub basis: &'static str,
    pub duration: Option<f64>,
}

/// At most three ten-second excerpts, one process at a time. Dropping this
/// future kills the current child; callers can select their own cancellation.
pub async fn prepare(
    path: &Path,
    preparation: &Preparation,
    target: f64,
) -> Result<Decision, String> {
    preparation.validate()?;
    if let Some(db) = gain_db(preparation, target)? {
        return Ok(Decision {
            gain_db: db,
            duration: preparation.analysis.as_ref().map(|a| a.duration),
            basis: if preparation.extensions.contains_key(MIX_FIELD) {
                "Prepared main-section loudness"
            } else {
                "Prepared whole-song loudness"
            },
        });
    }
    if preparation.extensions.contains_key("loudness")
        || preparation.extensions.contains_key(MIX_FIELD)
    {
        return Err("Saved loudness is invalid; repair the preparation before playback".into());
    }
    tokio::time::timeout(Duration::from_secs(8), measure(path, preparation, target))
        .await
        .map_err(|_| {
            "Song loudness preparation exceeded eight seconds; playback was not substituted"
                .to_string()
        })?
}
async fn bounded_output(
    mut command: std::process::Command,
    meter: bool,
) -> Result<Vec<u8>, String> {
    let mut child = tokio::process::Command::from({
        command
            .stdin(Stdio::null())
            .stdout(if meter { Stdio::null() } else { Stdio::piped() })
            .stderr(if meter { Stdio::piped() } else { Stdio::null() });
        command
    })
    .kill_on_drop(true)
    .spawn()
    .map_err(|e| format!("Loudness tool unavailable: {e}"))?;
    let mut bytes = Vec::new();
    if meter {
        child
            .stderr
            .take()
            .ok_or("Meter output unavailable")?
            .take(OUTPUT_LIMIT + 1)
            .read_to_end(&mut bytes)
            .await
    } else {
        child
            .stdout
            .take()
            .ok_or("Duration output unavailable")?
            .take(OUTPUT_LIMIT + 1)
            .read_to_end(&mut bytes)
            .await
    }
    .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > OUTPUT_LIMIT {
        return Err("Loudness tool output exceeded its limit".into());
    }
    if !child.wait().await.map_err(|e| e.to_string())?.success() {
        return Err(
            "Song loudness could not be measured; original audio and preparation were retained"
                .into(),
        );
    }
    Ok(bytes)
}
async fn measure(path: &Path, preparation: &Preparation, target: f64) -> Result<Decision, String> {
    let mut probe = crate::command("ffprobe");
    probe
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(path);
    let bytes = bounded_output(probe, false).await?;
    let duration = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0. && *v <= 21600.)
        .ok_or("Song duration is unavailable or outside the six-hour limit")?;
    let start = preparation.cue_in;
    let end = preparation.cue_out.unwrap_or(duration).min(duration);
    if end <= start {
        return Err("Song has no playable region for loudness measurement".into());
    }
    // Short sampler/clip material has no reliable main-section R128 estimate.
    if end - start < 3. {
        return Ok(Decision {
            gain_db: 0.,
            duration: Some(duration),
            basis: "Short clip: automatic loudness not applied",
        });
    }
    let length = ((end - start) / 3.).min(10.);
    let mut loudest: Option<Loudness> = None;
    for fraction in [0.2, 0.5, 0.8] {
        let at = (start + (end - start) * fraction - length / 2.).clamp(start, end - length);
        let mut command = crate::command("ffmpeg");
        command
            .args([
                "-nostdin",
                "-hide_banner",
                "-nostats",
                "-threads",
                "1",
                "-ss",
                &at.to_string(),
                "-t",
                &length.to_string(),
                "-i",
            ])
            .arg(path)
            .args([
                "-vn",
                "-af",
                "ebur128=peak=true:framelog=verbose",
                "-f",
                "null",
                "-",
            ]);
        let measured = meter_values(&bounded_output(command, true).await?)?;
        if measured.integrated_lufs <= -69.9 && measured.true_peak_dbtp == f64::NEG_INFINITY {
            continue; // An actually silent excerpt, not a tool error or another audio source.
        }
        if !measured.valid() {
            return Err("Invalid loudness measurement; song was not substituted".into());
        }
        if loudest.is_none_or(|previous| measured.integrated_lufs > previous.integrated_lufs) {
            loudest = Some(measured);
        }
    }
    let measured = loudest.ok_or("No measurable song excerpts")?;
    let mut session = Preparation::default();
    session.extensions.insert(
        "loudness".into(),
        serde_json::to_value(measured).map_err(|e| e.to_string())?,
    );
    Ok(Decision {
        gain_db: gain_db(&session, target)?.ok_or("Measured loudness unavailable")?,
        duration: Some(duration),
        basis: "Session probe: loudest of three bounded excerpts",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn prepared_song_needs_no_file_or_process_and_bad_metadata_never_changes_measurement() {
        let mut p = Preparation::default();
        p.extensions.insert(
            "loudness".into(),
            serde_json::json!({"integrated_lufs":-18.,"true_peak_dbtp":-1.,"lra_lu":2.}),
        );
        let original = p.clone();
        assert_eq!(
            prepare(Path::new("not-a-file"), &p, -14.)
                .await
                .unwrap()
                .gain_db,
            4.
        );
        assert_eq!(p, original);
        p.extensions
            .insert(MIX_FIELD.into(), serde_json::json!({"version":999}));
        assert!(prepare(Path::new("not-a-file"), &p, -14.).await.is_err());
    }
    #[test]
    #[ignore = "child fixture; invoked by cancellation test"]
    fn fixture_child() {
        use std::io::{Read, Write};
        let Ok(address) = std::env::var("AMP_VOLUME_PROBE_CHILD") else {
            return;
        };
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        socket.write_all(&[1]).unwrap();
        let mut byte = [0];
        let _ = socket.read_exact(&mut byte);
    }
    #[tokio::test]
    async fn cancelling_a_blocked_meter_kills_its_actual_child_without_polling() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "loudness::probe::tests::fixture_child",
                "--ignored",
                "--nocapture",
            ])
            .env(
                "AMP_VOLUME_PROBE_CHILD",
                listener.local_addr().unwrap().to_string(),
            );
        let mut pending = Box::pin(bounded_output(command, false));
        let (mut socket, _) = tokio::select! {
            result=&mut pending=>panic!("Meter unexpectedly finished: {result:?}"),
            connected=tokio::time::timeout(Duration::from_secs(5),listener.accept())=>connected.unwrap().unwrap(),
        };
        let mut byte = [0];
        tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut byte))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(byte, [1]);
        drop(pending);
        let closed = tokio::time::timeout(Duration::from_secs(3), socket.read(&mut byte))
            .await
            .unwrap();
        // Windows reports a force-killed child's socket as reset; Unix usually
        // reports EOF. Both prove termination, rather than waiting on a timer.
        assert!(
            matches!(closed, Ok(0))
                || closed.is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset),
            "The actual child must exit when its owner cancels"
        );
    }
    #[tokio::test]
    #[ignore = "requires FFmpeg; generated unprepared audio, no physical playback"]
    async fn f12_unprepared_song_with_silent_intro_is_measured_without_writing_preparation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("intro.wav");
        assert!(
            crate::command("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=12",
                    "-af",
                    "volume='if(lt(t,6),0,1)':eval=frame",
                    "-ac",
                    "2"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let original = std::fs::read(&path).unwrap();
        let p = Preparation::default();
        let unchanged = p.clone();
        let decision = prepare(&path, &p, -14.).await.unwrap();
        assert!(
            decision.gain_db > 3. && decision.gain_db < 9.,
            "{decision:?}"
        );
        assert_eq!(decision.duration, Some(12.));
        assert_eq!(p, unchanged);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
        assert!(
            prepare(&directory.path().join("missing.wav"), &p, -14.)
                .await
                .is_err()
        );
    }
}
