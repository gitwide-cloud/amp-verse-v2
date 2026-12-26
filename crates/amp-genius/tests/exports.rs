use amp_engine_sdk::{Engine, FakeCore, Origin, Outcome, Request};
use amp_genius_deep::Deep;
use amp_genius_quick::scan_file;
use serde_json::json;
use std::{path::PathBuf, process::Command, sync::Arc, time::Duration};

// AMP_TEST_AUDIO_DIR may be a UNC share. No input files or installed codecs are needed.
#[tokio::test]
#[ignore = "requires FFmpeg with libmp3lame on PATH or AMP_TEST_FFMPEG"]
async fn generated_exports_scan_and_produce_a_grid() {
    let root = std::env::var_os("AMP_TEST_AUDIO_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = tempfile::tempdir_in(root).unwrap();
    let ffmpeg = std::env::var_os("AMP_TEST_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let ctx = Arc::new(FakeCore::default()).ctx("deep".parse().unwrap(), dir.path().into());
    let mut deep = Deep::default();
    let mut accepted_partial = Vec::new();
    for rate in [44100, 48000] {
        for (format, args) in [
            ("pcm.wav", &["-c:a", "pcm_s16le", "-f", "wav"][..]),
            (
                "cbr.mp3",
                &[
                    "-c:a",
                    "libmp3lame",
                    "-b:a",
                    "192k",
                    "-id3v2_version",
                    "0",
                    "-f",
                    "mp3",
                ],
            ),
            (
                "vbr.mp3",
                &[
                    "-c:a",
                    "libmp3lame",
                    "-q:a",
                    "3",
                    "-id3v2_version",
                    "0",
                    "-f",
                    "mp3",
                ],
            ),
        ] {
            let name = format!(
                "AU “We Win” – {} (1) {rate} {format}",
                "EDM Anthem ".repeat(8)
            );
            let path = dir.path().join(&name);
            // Stereo 120 BPM chord pulses, bracketed by five seconds of silence.
            let signal = format!(
                r"aevalsrc=between(t\,5\,17)*exp(-8*mod(t\,0.5))*(sin(2*PI*220*t)+sin(2*PI*261.63*t)+sin(2*PI*329.63*t))/4:s={rate}:d=22"
            );
            let result = Command::new(&ffmpeg)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &signal,
                    "-ac",
                    "2",
                    "-map_metadata",
                    "-1",
                    "-fflags",
                    "+bitexact",
                ])
                .args(args)
                .arg(&path)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let quick = scan_file(&path, None).unwrap();
            eprintln!(
                "{rate} {format} bpm={} key={} energy={}",
                quick["bpm"], quick["key"], quick["energy"]
            );
            assert!(quick["bpm"].as_f64().is_some_and(|b| (b - 120.).abs() < 2.));
            assert!(quick["key"].as_str().is_some_and(|k| !k.is_empty()));
            assert!(quick["energy"].is_number());
            let req = Request {
                id: 1,
                engine: "deep".parse().unwrap(),
                method: "analyze".into(),
                params: json!({"id":name,"input":path,"quick":quick}),
                origin: Origin::Engine {
                    engine: "genius".parse().unwrap(),
                },
            };
            let grid = tokio::time::timeout(Duration::from_secs(60), async {
                loop {
                    match deep.handle(req.clone(), &ctx).await {
                        Outcome::Ok(v) if v["pending"] == true => {
                            tokio::time::sleep(Duration::from_millis(50)).await
                        }
                        Outcome::Ok(v) => break v,
                        Outcome::Error(e) => panic!("{format} {e:?}"),
                    }
                }
            })
            .await
            .unwrap();
            let beats = grid["beats"].as_array().unwrap();
            assert!(
                beats.len() >= 16
                    && beats
                        .windows(2)
                        .all(|b| b[0].as_f64().unwrap() < b[1].as_f64().unwrap())
            );
            if format.ends_with(".mp3") {
                let len = path.metadata().unwrap().len();
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_len(len / 2)
                    .unwrap();
                match scan_file(&path, None) {
                    Err(e) => {
                        assert_eq!(e.code, amp_engine_sdk::ErrorCode::Failed);
                        assert_eq!(e.message, "Cannot decode this track.");
                    }
                    Ok(_) => accepted_partial.push((rate, format)),
                }
            }
        }
    }
    assert!(
        accepted_partial.is_empty(),
        "Accepted truncated files: {accepted_partial:?}"
    );
}
