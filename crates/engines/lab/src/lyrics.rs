//! Optional local lyric detection for Genius. A single cancellable worker owns
//! its temporary audio and transcript. No media leaves the machine.
use super::*;
use std::{
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub struct Scan {
    id: String,
    cancel: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<Result<Value, ApiError>>,
}
impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
pub async fn poll(active: &mut Option<Scan>, ctx: &Ctx, p: &Value) -> Result<Value, ApiError> {
    let id = p["id"].as_str().ok_or_else(bad)?;
    if p["cancel"] == true {
        if let Some(scan) = active.as_ref().filter(|s| s.id == id) {
            scan.cancel.store(true, Ordering::Release);
        }
        return Ok(json!({"cancelled":true}));
    }
    let pending = json!({"pending":true});
    if let Some(scan) = active {
        if scan.id != id && !scan.task.is_finished() {
            scan.cancel.store(true, Ordering::Release);
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Lyric analysis is finishing.",
            ));
        }
        if scan.id == id {
            if !scan.task.is_finished() {
                return Ok(pending);
            }
            let mut done = active.take().ok_or_else(failed)?;
            return (&mut done.task).await.map_err(|_| failed())?;
        }
    }
    let path = PathBuf::from(p["path"].as_str().ok_or_else(bad)?);
    let assets = std::env::var_os("AMP_LAB_SPEECH_ASSETS")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::NotInstalled,
                "Lab speech recognition is not installed.",
            )
        })?;
    let program = assets.join(if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    });
    let weights = assets.join("models/ggml-base.en.bin");
    if !program.is_file() || !weights.is_file() {
        return Err(ApiError::new(
            ErrorCode::NotInstalled,
            "Lab speech recognition is not installed.",
        ));
    }
    let dir = tempfile::tempdir_in(ctx.data_dir()).map_err(|_| failed())?;
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    *active = Some(Scan {
        id: id.into(),
        cancel,
        task: tokio::task::spawn_blocking(move || {
            recognize(&dir, &path, &program, &weights, &flag)
        }),
    });
    Ok(pending)
}
fn recognize(
    dir: &tempfile::TempDir,
    path: &Path,
    program: &Path,
    weights: &Path,
    stop: &AtomicBool,
) -> Result<Value, ApiError> {
    let wav = dir.path().join("audio.wav");
    let target = dir.path().join("output");
    encode(path, &wav, stop)?;
    let mut child = amp_process::command(program)
        .current_dir(program.parent().ok_or_else(failed)?)
        .arg("-m")
        .arg(weights)
        .arg("-f")
        .arg(&wav)
        .args(["-t", "2", "-otxt", "-of"])
        .arg(&target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failed())?;
    let timer = Instant::now();
    loop {
        if stop.load(Ordering::Acquire) || timer.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failed());
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(failed()),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    let output = target.with_extension("txt");
    if output.metadata().map_err(|_| failed())?.len() > 32768 {
        return Err(failed());
    }
    let text = std::fs::read_to_string(output).map_err(|_| failed())?;
    Ok(json!({"text":text}))
}

fn encode(path: &Path, wav: &Path, stop: &AtomicBool) -> Result<(), ApiError> {
    let mut writer = hound::WavWriter::create(
        wav,
        hound::WavSpec {
            sample_rate: 16000,
            channels: 1,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .map_err(|_| failed())?;
    // Three 48 kHz stereo frames yield one mono sample for Whisper.
    const LIMIT: u32 = 240 * 16000;
    let mut sum = 0f32;
    let mut count = 0;
    let decoded = amp_pcm::blocks(path, 0., |block, _| {
        if stop.load(Ordering::Acquire) {
            return Err(String::new());
        }
        for sample in block {
            sum += sample;
            count += 1;
            if count == 6 {
                writer
                    .write_sample(((sum / 6.).clamp(-1., 1.) * 32767.) as i16)
                    .map_err(|e| e.to_string())?;
                sum = 0.;
                count = 0;
                if writer.duration() >= LIMIT {
                    return Err(String::new());
                }
            }
        }
        Ok(())
    });
    if stop.load(Ordering::Acquire)
        || writer.duration() == 0
        || (decoded.is_err() && writer.duration() < LIMIT)
    {
        return Err(failed());
    }
    writer.finalize().map_err(|_| failed())
}

#[test]
fn lyric_worker_encodes_local_mono_and_obeys_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("song.wav");
    let output = dir.path().join("voice.wav");
    let mut source = hound::WavWriter::create(
        &input,
        hound::WavSpec {
            sample_rate: 48000,
            channels: 2,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..96000 {
        source.write_sample(512i16).unwrap()
    }
    source.finalize().unwrap();
    encode(&input, &output, &AtomicBool::new(false)).unwrap();
    let read = hound::WavReader::open(&output).unwrap();
    assert_eq!(read.spec().sample_rate, 16000);
    assert_eq!(read.spec().channels, 1);
    assert!(read.duration().abs_diff(16000) < 64);
    drop(read);
    assert!(encode(&input, &output, &AtomicBool::new(true)).is_err());
}
